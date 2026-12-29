//! SPIKE, not production code. Moves the vertices of an exported mesh onto the surface that the
//! scripts themselves describe, instead of the one that the grid holds.
//!
//! The scripts of a pipeline are chained into one function of a point. Every step is a WESL module
//! of its own, so the compiler keeps their names apart. What a step imports from
//! `distill::script` comes from a stand-in, whose `sample_sdf` calls the step before it.

use std::{fmt::Write, time::Instant};

use distill_core::{ModelUnit, TriangleMesh};
use glam::{Vec3, Vec4};
use wesl::syntax::{DeclarationKind, GlobalDeclaration, TranslationUnit};

use crate::{
    ParameterType, Script, ValueUnit, attributes, shaders,
    value_unit::millimetres,
    wgpu_helpers::{
        buffer_group, filled_buffer, group_layout, pipeline, pipeline_layout, read_write,
        readback_buffer, shader, uniform, uniform_buffer,
    },
};

/// Few enough points for one submission to stay short, however heavy the chain is.
const POINTS_AT_ONCE: usize = 1 << 15;
const NEWTON_STEPS: u32 = 12;
/// The most times that all edges are looked at to flip them.
const FLIP_ROUNDS: usize = 8;
/// How much closer to the surface an edge has to get to be flipped, in voxels.
const FLIP_GAIN: f32 = 0.01;

/// What refining did. All distances are in voxels.
#[derive(Debug)]
pub struct ExactReport {
    pub steps: usize,
    pub compile_wesl_ms: f64,
    pub compile_driver_ms: f64,
    pub compile_dual_ms: f64,
    pub refine_ms: f64,
    pub dual_ms: f64,
    pub vertices_before: Spread,
    pub vertices_after: Spread,
    /// At the middle of each triangle, where its flatness shows.
    pub faces_before: Spread,
    pub faces_after: Spread,
    pub faces_dual: Spread,
    /// Triangles that ended up facing the other way.
    pub flipped: usize,
    pub flipped_dual: usize,
    /// The faces of dual contouring before edges are flipped.
    pub faces_unflipped: Spread,
    pub edges_flipped: usize,
    pub flip_ms: f64,
    /// Triangles that face against the surface: with surface nets, and with dual contouring
    /// before and after edges are flipped.
    pub against: [usize; 3],
    /// Cells that the grid's surface passes through, but the exact one does not.
    pub cells_without_crossing: usize,
    /// The vertices of dual contouring, before and after they are moved onto the surface.
    pub dual_solved: Spread,
    pub dual_landed: Spread,
}

#[derive(Debug)]
pub struct Spread {
    pub mean: f32,
    pub p99: f32,
    pub max: f32,
}

impl Spread {
    fn of(points: &[Vec4], voxel: f32) -> Self {
        let mut all: Vec<f32> = points.iter().map(|p| p.w / voxel).collect();
        all.sort_by(f32::total_cmp);
        Self {
            mean: (all.iter().map(|v| f64::from(*v)).sum::<f64>() / all.len() as f64) as f32,
            p99: all[(all.len() - 1) * 99 / 100],
            max: all[all.len() - 1],
        }
    }
}

/// The script `text` as a module of the chain, with its values written in as constants.
fn step_module(text: &str, index: usize, unit: Option<ModelUnit>) -> Result<String, String> {
    let script = Script::compile(text).map_err(|e| e.to_string())?;
    let (mut source, _) = attributes::take(text).map_err(|e| e.to_string())?;
    let parsed: TranslationUnit = source.parse().map_err(|e| format!("{e}"))?;
    for node in parsed.global_declarations.iter().rev() {
        let GlobalDeclaration::Declaration(declaration) = node.node() else {
            continue;
        };
        if declaration.kind != DeclarationKind::Override {
            continue;
        }
        let name = declaration.ident.to_string();
        let parameter = (script.parameters().iter())
            .find(|p| p.name == name)
            .ok_or_else(|| format!("no parameter {name}"))?;
        let value = match (&parameter.formula, parameter.default) {
            (Some(formula), _) => formula.clone(),
            (None, Some(value)) => {
                let factor = parameter
                    .unit
                    .unwrap_or(ValueUnit::MODEL)
                    .in_other(ValueUnit::MODEL, unit);
                match parameter.ty {
                    ParameterType::F32 => format!("{:?}", (value * factor) as f32),
                    ParameterType::Bool => (value != 0.0).to_string(),
                    ParameterType::I32 | ParameterType::U32 => format!("{value:.0}"),
                }
            }
            (None, None) => return Err(format!("{name} has no value")),
        };
        let constant = format!("const {name}: {} = {value};", parameter.ty);
        source.replace_range(node.span().range(), &constant);
    }
    if source.contains("distill::{") {
        return Err("the spike only follows imports written as `distill::script::…`".into());
    }
    Ok(source.replace("distill::script", &format!("package::input_{index}")))
}

/// The stand-in for `distill::script` that step `index` imports from.
fn input_module(index: usize, voxel: f32, grid_min: Vec3, far: f32, mm: f32) -> String {
    let (import, read) = match index {
        0 => (String::new(), format!("{far:?}")),
        _ => (
            format!("import package::chain_{}::field;", index - 1),
            "field(p)".to_string(),
        ),
    };
    let [x, y, z] = grid_min.to_array();
    format!(
        "{import}
fn sample_sdf(p: vec3<f32>) -> f32 {{ return {read}; }}
fn voxel_size() -> f32 {{ return {voxel:?}; }}
fn mm(amount: f32) -> f32 {{ return amount / {mm:?}; }}
fn cm(amount: f32) -> f32 {{ return mm(10.0 * amount); }}
fn metres(amount: f32) -> f32 {{ return mm(1000.0 * amount); }}
fn inches(amount: f32) -> f32 {{ return mm(25.4 * amount); }}
fn voxel_center(id: vec3<u32>) -> vec3<f32> {{
    return vec3<f32>({x:?}, {y:?}, {z:?}) + (vec3<f32>(id) + 0.5) * {voxel:?};
}}
fn surface_normal(p: vec3<f32>) -> vec3<f32> {{ return surface_normal_over(p, {voxel:?}); }}
fn surface_normal_over(p: vec3<f32>, reach: f32) -> vec3<f32> {{
    let x = vec3<f32>(reach, 0.0, 0.0);
    let slope = vec3<f32>(
        sample_sdf(p + x) - sample_sdf(p - x),
        sample_sdf(p + x.yxz) - sample_sdf(p - x.yxz),
        sample_sdf(p + x.yzx) - sample_sdf(p - x.yzx),
    );
    return slope / max(length(slope), 1e-20);
}}
fn blur(p: vec3<f32>, radius: f32) -> f32 {{
    var sum = 0.0;
    for (var i = 0u; i < 16u; i++) {{
        let height = 1.0 - (f32(i) + 0.5) / 16.0;
        let angle = 2.39996323 * f32(i);
        let across = sqrt(1.0 - height * height);
        let direction = vec3<f32>(across * cos(angle), height, across * sin(angle));
        let out = radius * pow(fract(0.618034 * f32(i) + 0.5), 1.0 / 3.0);
        sum += sample_sdf(p + out * direction) + sample_sdf(p - out * direction);
    }}
    return sum / 32.0;
}}
"
    )
}

/// Moves each point to where the chain is zero, by Newton's method along its slope. A point stays
/// where it was unless that brings it closer, and never moves by more than a voxel.
const REFINE: &str = "
struct Settings { voxel: f32, steps: u32, count: u32, unused: u32 }
@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var<storage, read_write> points: array<vec4<f32>>;

fn slope(p: vec3<f32>) -> vec3<f32> {
    let h = 0.02 * settings.voxel;
    let x = vec3<f32>(h, 0.0, 0.0);
    return vec3<f32>(
        field(p + x) - field(p - x),
        field(p + x.yxz) - field(p - x.yxz),
        field(p + x.yzx) - field(p - x.yzx),
    ) / (2.0 * h);
}

fn onto_surface(start: vec3<f32>) -> vec4<f32> {
    var p = start;
    var best = start;
    var best_off = 1e20;
    for (var i = 0u; i <= settings.steps; i++) {
        let d = field(p);
        let g = slope(p);
        let steep = max(length(g), 1e-6);
        let off = abs(d) / steep;
        if (off < best_off) {
            best = p;
            best_off = off;
        }
        p -= clamp(d / steep, -0.5 * settings.voxel, 0.5 * settings.voxel) * g / steep;
        let moved = p - start;
        p = start + moved * min(1.0, settings.voxel / max(length(moved), 1e-20));
    }
    return vec4<f32>(best, best_off);
}

@compute @workgroup_size(64)
fn refine(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= settings.count) { return; }
    points[id.x] = onto_surface(points[id.x].xyz);
}

// The way that the surface faces at each point.
@compute @workgroup_size(64)
fn facing(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= settings.count) { return; }
    points[id.x] = vec4<f32>(slope(points[id.x].xyz), 0.0);
}

fn corner(i: u32) -> vec3<f32> {
    return vec3<f32>(vec3<u32>(i, i >> 1u, i >> 2u) & vec3<u32>(1u));
}

// Dual contouring. A point is the lowest corner of a cell, and becomes the cell's vertex: the
// point nearest to all the planes that touch the surface where it crosses the cell's edges. Its
// `w` is negative if the surface crosses none.
@compute @workgroup_size(64)
fn contour(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= settings.count) { return; }
    let low = points[id.x].xyz;
    let size = settings.voxel;
    var solid: array<bool, 8>;
    for (var i = 0u; i < 8u; i++) {
        solid[i] = field(low + size * corner(i)) < 0.0;
    }
    // Everything below is relative to the cell, whose sides are 1.
    var crossings: array<vec3<f32>, 12>;
    var normals: array<vec3<f32>, 12>;
    var count = 0u;
    var mass = vec3<f32>(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        for (var i = 0u; i < 8u; i++) {
            let j = i | (1u << axis);
            if (i == j || solid[i] == solid[j]) { continue; }
            // Keep `a` in the solid and `b` out of it.
            var a = corner(select(j, i, solid[i]));
            var b = corner(select(i, j, solid[i]));
            for (var k = 0u; k < 16u; k++) {
                let middle = 0.5 * (a + b);
                if (field(low + size * middle) < 0.0) { a = middle; } else { b = middle; }
            }
            let at = 0.5 * (a + b);
            let g = slope(low + size * at);
            crossings[count] = at;
            normals[count] = g / max(length(g), 1e-6);
            mass += at;
            count++;
        }
    }
    if (count == 0u) {
        points[id.x].w = -1.0;
        return;
    }
    mass /= f32(count);

    var m = mat3x3<f32>();
    var right = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        let n = normals[i];
        m += mat3x3<f32>(n * n.x, n * n.y, n * n.z);
        right += n * dot(n, crossings[i] - mass);
    }
    // The eigenvectors of `m`, by Jacobi's method.
    var vectors = mat3x3<f32>(1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
    for (var turn = 0u; turn < 15u; turn++) {
        let r = turn % 3u;
        let i = select(0u, 1u, r == 2u);
        let j = select(2u, 1u, r == 0u);
        if (abs(m[i][j]) < 1e-9) { continue; }
        let theta = (m[j][j] - m[i][i]) / (2.0 * m[i][j]);
        let t = select(-1.0, 1.0, theta >= 0.0) / (abs(theta) + sqrt(theta * theta + 1.0));
        let c = 1.0 / sqrt(t * t + 1.0);
        let s = t * c;
        var rotation = mat3x3<f32>(1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
        rotation[i][i] = c;
        rotation[j][j] = c;
        rotation[j][i] = s;
        rotation[i][j] = -s;
        m = transpose(rotation) * m * rotation;
        vectors = vectors * rotation;
    }
    let values = vec3<f32>(m[0][0], m[1][1], m[2][2]);
    let largest = max(values.x, max(values.y, values.z));
    // Start from the middle of the crossings. Add one direction at a time, the firmest first,
    // for as long as the vertex stays in its cell: one for a face, two for an edge, three for a
    // corner.
    var used = vec3<bool>(false);
    var order = vec3<u32>(0u);
    var vertex = mass;
    var sum = mass;
    for (var rank = 0u; rank < 3u; rank++) {
        var next = 3u;
        for (var i = 0u; i < 3u; i++) {
            if (!used[i] && (next == 3u || values[i] > values[next])) { next = i; }
        }
        if (values[next] < 0.02 * largest) { break; }
        used[next] = true;
        order[rank] = next;
        sum += vectors[next] * dot(vectors[next], right) / values[next];
        if (all(sum >= vec3<f32>(-0.001)) && all(sum <= vec3<f32>(1.001))) {
            vertex = sum;
        } else if (rank == 1u) {
            // The nearest point of the edge is outside the cell. Slide along the edge, back into
            // the cell if it passes through it.
            let along = cross(vectors[order.x], vectors[next]);
            let safe = select(along, vec3<f32>(1e-9), abs(along) < vec3<f32>(1e-9));
            let one = -sum / safe;
            let other = (1.0 - sum) / safe;
            let low_t = min(one, other);
            let high_t = max(one, other);
            let first = max(low_t.x, max(low_t.y, low_t.z));
            let last = min(high_t.x, min(high_t.y, high_t.z));
            if (first <= last) { vertex = sum + along * clamp(0.0, first, last); }
        }
    }
    points[id.x] = vec4<f32>(low + size * vertex, 0.0);
}
";

/// Runs `refine` over `points`, and returns them with how far each is off in `w`.
fn run(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    (layout, pipeline): (&wgpu::BindGroupLayout, &wgpu::ComputePipeline),
    voxel: f32,
    steps: u32,
    points: &[Vec4],
) -> Result<Vec<Vec4>, String> {
    let mut out = Vec::with_capacity(points.len());
    // Heavy chains need fewer points at once, or a submission holds up the desktop.
    let at_once = std::env::var("DISTILL_EXACT_POINTS").ok();
    let at_once = at_once
        .and_then(|n| n.parse().ok())
        .unwrap_or(POINTS_AT_ONCE);
    for part in points.chunks(at_once) {
        let settings = [voxel.to_bits(), steps, part.len() as u32, 0];
        let settings = uniform_buffer(device, "exact settings", &settings);
        let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC;
        let floats: Vec<[f32; 4]> = part.iter().map(|p| p.to_array()).collect();
        let buffer = filled_buffer(device, "exact points", bytemuck::cast_slice(&floats), usage);
        let back = readback_buffer(device, "exact readback", buffer.size());
        let group = buffer_group(device, "exact", layout, &[(0, &settings), (1, &buffer)]);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((part.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&buffer, 0, &back, 0, buffer.size());
        queue.submit([encoder.finish()]);
        back.slice(..).map_async(wgpu::MapMode::Read, |_| ());
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("{e:?}"))?;
        let mapped = (back.slice(..).get_mapped_range()).map_err(|e| format!("{e:?}"))?;
        let words: Vec<f32> = bytemuck::pod_collect_to_vec(&mapped[..]);
        out.extend(words.chunks_exact(4).map(Vec4::from_slice));
    }
    Ok(out)
}

/// Flips edges between two triangles where the other diagonal lies closer to the surface. This
/// closes the notches that are left where a sharp edge passes through the side of a cell without
/// enclosing one of its corners, as that cell gets no vertex. `off` measures points. Returns how
/// many edges were flipped.
fn flip_edges(
    mesh: &mut TriangleMesh,
    voxel: f32,
    off: impl Fn(&[Vec4]) -> Result<Vec<Vec4>, String>,
) -> Result<usize, String> {
    let key = |a: u32, b: u32| (u64::from(a.min(b)) << 32) | u64::from(a.max(b));
    let mut flipped = 0;
    for _ in 0..FLIP_ROUNDS {
        // Each edge with a triangle that it belongs to, and which of its edges it is.
        let mut edges: Vec<(u64, u32, u8)> = Vec::with_capacity(mesh.triangles.len() * 3);
        for (t, corners) in mesh.triangles.iter().enumerate() {
            for i in 0..3 {
                let edge = key(corners[i], corners[(i + 1) % 3]);
                edges.push((edge, t as u32, i as u8));
            }
        }
        edges.sort_unstable();
        let at = |i: u32| mesh.positions[i as usize];
        let middle = |a: u32, b: u32| ((at(a) + at(b)) / 2.0).extend(0.0);
        // The edges that join exactly two triangles, as [a, b, x, y] and the triangles: abx, bay.
        let pairs: Vec<([u32; 4], [u32; 2])> = (edges.chunk_by(|a, b| a.0 == b.0))
            .filter(|uses| uses.len() == 2)
            .filter_map(|uses| {
                let corner = |(_, t, i): (u64, u32, u8), n: usize| {
                    mesh.triangles[t as usize][(i as usize + n) % 3]
                };
                let [one, other] = [uses[0], uses[1]];
                let [a, b, x, y] = [
                    corner(one, 0),
                    corner(one, 1),
                    corner(one, 2),
                    corner(other, 2),
                ];
                (corner(other, 0) == b && x != y).then_some(([a, b, x, y], [one.1, other.1]))
            })
            .collect();
        let now = off(&pairs
            .iter()
            .map(|([a, b, ..], _)| middle(*a, *b))
            .collect::<Vec<_>>())?;
        let candidates: Vec<_> = (pairs.iter().zip(&now))
            .filter(|(_, now)| now.w > FLIP_GAIN * voxel)
            .map(|(pair, now)| (*pair, now.w))
            .collect();
        let then: Vec<Vec4> = (candidates.iter())
            .map(|(([_, _, x, y], _), _)| middle(*x, *y))
            .collect();
        let then = off(&then)?;
        let normal = |a, b, c| (at(b) - at(a)).cross(at(c) - at(a));
        let mut gains: Vec<_> = (candidates.iter().zip(&then))
            .map(|((pair, now), then)| (now - then.w, *pair))
            .filter(|(gain, ([a, b, x, y], _))| {
                let before = normal(*a, *b, *x) + normal(*b, *a, *y);
                let after = [normal(*a, *y, *x), normal(*y, *b, *x)];
                let exists = edges
                    .binary_search_by_key(&key(*x, *y), |edge| edge.0)
                    .is_ok();
                *gain > FLIP_GAIN * voxel && !exists && after.iter().all(|n| n.dot(before) > 0.0)
            })
            .collect();
        gains.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Best first, and each triangle at most once a round.
        let mut touched = std::collections::HashSet::new();
        let mut added = std::collections::HashSet::new();
        let before = flipped;
        for (_, ([a, b, x, y], [one, other])) in gains {
            let free = !touched.contains(&one) && !touched.contains(&other);
            if free && added.insert(key(x, y)) {
                touched.extend([one, other]);
                mesh.triangles[one as usize] = [a, y, x];
                mesh.triangles[other as usize] = [y, b, x];
                flipped += 1;
            }
        }
        if flipped == before {
            break;
        }
    }
    Ok(flipped)
}

/// Two versions of `nets`, the mesh that surface nets made with a vertex in each of `cells`. They
/// follow the exact surface of `scripts`, run in order on an empty field. The first only has its
/// vertices moved onto that surface. The second is made with dual contouring, so it has edges.
pub fn refine_mesh(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    grid: &distill_core::SdfGrid,
    model_unit: Option<ModelUnit>,
    scripts: &[String],
    nets: &TriangleMesh,
    cells: &[glam::UVec3],
) -> Result<(TriangleMesh, TriangleMesh, ExactReport), String> {
    let Some(last) = scripts.len().checked_sub(1) else {
        return Err("there are no steps".into());
    };
    let started = Instant::now();
    let far = grid.extent().length();
    let mut modules = Vec::new();
    for (i, text) in scripts.iter().enumerate() {
        let step = step_module(text, i, model_unit).map_err(|e| format!("step {i}: {e}"))?;
        modules.push((format!("step_{i}"), step));
        let mm = millimetres(model_unit);
        let input = input_module(i, grid.voxel_size, grid.min, far, mm);
        modules.push((format!("input_{i}"), input));
        let mut chain = String::new();
        _ = write!(
            chain,
            "import package::step_{i}::sdf;\nimport package::input_{i}::sample_sdf;\n\
             fn field(p: vec3<f32>) -> f32 {{ return sdf(p, sample_sdf(p)); }}\n"
        );
        modules.push((format!("chain_{i}"), chain));
    }
    let main = format!("import package::chain_{last}::field;\n{REFINE}");
    let compiled = shaders::compile_with(&main, &modules).map_err(|e| e.report)?;
    let wgsl_bytes = compiled.wgsl.len();
    if let Ok(path) = std::env::var("DISTILL_EXACT_WGSL") {
        _ = std::fs::write(path, &compiled.wgsl);
    }
    let compile_wesl_ms = started.elapsed().as_secs_f64() * 1e3;
    eprintln!("STAGE joined {compile_wesl_ms:.0} ms, {} bytes", wgsl_bytes);

    let started = Instant::now();
    let layout = group_layout(device, "exact", &[uniform(0), read_write(1)]);
    let pipelines = pipeline_layout(device, "exact", &[Some(&layout)]);
    let module = shader(device, "exact", compiled);
    let pipeline = pipeline(device, &pipelines, &module, "refine", &[]);
    let compile_driver_ms = started.elapsed().as_secs_f64() * 1e3;
    eprintln!("STAGE refine pipeline {compile_driver_ms:.0} ms");

    let started = Instant::now();
    let contour = crate::wgpu_helpers::pipeline(device, &pipelines, &module, "contour", &[]);
    let compile_dual_ms = started.elapsed().as_secs_f64() * 1e3;
    eprintln!("STAGE contour pipeline {compile_dual_ms:.0} ms");

    let voxel = grid.voxel_size;
    let go = |pipeline, steps, points: &[Vec4]| {
        run(device, queue, (&layout, pipeline), voxel, steps, points)
    };
    let off = |points: &[Vec4]| -> Result<Spread, String> {
        Ok(Spread::of(&go(&pipeline, 0, points)?, voxel))
    };
    let middles = |mesh: &TriangleMesh| -> Vec<Vec4> {
        (mesh.iter_triangles())
            .map(|t| ((t.a + t.b + t.c) / 3.0).extend(0.0))
            .collect()
    };
    // Surface nets writes the two triangles of each quad after each other.
    let turned = |mesh: &TriangleMesh| {
        let normal = |[a, b, c]: [u32; 3], of: &TriangleMesh| {
            let [a, b, c] = [a, b, c].map(|i| of.positions[i as usize]);
            (b - a).cross(c - a)
        };
        let quads = nets.triangles.chunks_exact(2);
        (quads.zip(mesh.triangles.chunks_exact(2)))
            .map(|(before, after)| {
                let facing: Vec3 = before.iter().map(|t| normal(*t, nets)).sum();
                let turned = after.iter().filter(|t| normal(**t, mesh).dot(facing) < 0.0);
                turned.count()
            })
            .sum()
    };

    let points: Vec<Vec4> = nets.positions.iter().map(|p| p.extend(0.0)).collect();
    let started = Instant::now();
    let refined = go(&pipeline, NEWTON_STEPS, &points)?;
    let refine_ms = started.elapsed().as_secs_f64() * 1e3;
    let mut exact = nets.clone();
    exact.positions = refined.iter().map(|p| p.truncate()).collect();

    // Dual contouring: the same cells and quads, with each vertex where the planes meet.
    let started = Instant::now();
    let corners: Vec<Vec4> = (cells.iter())
        .map(|cell| grid.voxel_center(*cell).extend(0.0))
        .collect();
    let solved = go(&contour, 0, &corners)?;
    let crossed: Vec<Vec4> = solved.iter().copied().filter(|p| p.w >= 0.0).collect();
    let dual_solved = off(&crossed)?;
    let starts: Vec<Vec4> = (solved.iter().zip(&refined))
        .map(|(solved, refined)| if solved.w < 0.0 { *refined } else { *solved })
        .collect();
    let landed = go(&pipeline, NEWTON_STEPS, &starts)?;
    let mut dual = exact.clone();
    dual.positions = landed.iter().map(|p| p.truncate()).collect();
    let cells_without_crossing = solved.len() - crossed.len();
    // Split each quad along the diagonal that lies closer to the surface.
    let mut diagonals = Vec::new();
    for quad in dual.triangles.chunks_exact(2) {
        let ([a, b, c], d) = (quad[0], quad[1][2]);
        let middle = |i: u32, j: u32| {
            ((dual.positions[i as usize] + dual.positions[j as usize]) / 2.0).extend(0.0)
        };
        diagonals.extend([middle(a, c), middle(b, d)]);
    }
    let diagonals = go(&pipeline, 0, &diagonals)?;
    for (quad, off) in (dual.triangles.chunks_exact_mut(2)).zip(diagonals.chunks_exact(2)) {
        // Only for a clear gain, so that flat faces keep an even pattern.
        if off[1].w + 1e-3 * voxel < off[0].w {
            let ([a, b, c], d) = (quad[0], quad[1][2]);
            quad[0] = [a, b, d];
            quad[1] = [b, c, d];
        }
    }
    let dual_ms = started.elapsed().as_secs_f64() * 1e3;
    let facing = crate::wgpu_helpers::pipeline(device, &pipelines, &module, "facing", &[]);
    // Triangles that face against the surface, leaving out slivers.
    let against = |mesh: &TriangleMesh| -> Result<usize, String> {
        let slopes = go(&facing, 0, &middles(mesh))?;
        let wrong = (mesh.iter_triangles().zip(&slopes)).filter(|(t, slope)| {
            let normal = (t.b - t.a).cross(t.c - t.a);
            normal.length() > 2e-3 * voxel * voxel && normal.dot(slope.truncate()) < 0.0
        });
        Ok(wrong.count())
    };
    let against_unflipped = against(&dual)?;
    let faces_unflipped = off(&middles(&dual))?;
    let flipped_dual = turned(&dual);
    let started = Instant::now();
    let edges_flipped = flip_edges(&mut dual, voxel, |points| go(&pipeline, 0, points))?;
    let flip_ms = started.elapsed().as_secs_f64() * 1e3;

    let report = ExactReport {
        steps: scripts.len(),
        compile_wesl_ms,
        compile_driver_ms,
        compile_dual_ms,
        refine_ms,
        dual_ms,
        vertices_before: off(&points)?,
        vertices_after: Spread::of(&refined, voxel),
        faces_before: off(&middles(nets))?,
        faces_after: off(&middles(&exact))?,
        faces_dual: off(&middles(&dual))?,
        flipped: turned(&exact),
        flipped_dual,
        faces_unflipped,
        edges_flipped,
        flip_ms,
        against: [against(nets)?, against_unflipped, against(&dual)?],
        cells_without_crossing,
        dual_solved,
        dual_landed: Spread::of(&landed, voxel),
    };
    Ok((exact, dual, report))
}
