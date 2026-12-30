//! Tests the exact mesh of shapes whose surface is known.

use distill_core::{Aabb, Bvh, Field, SdfGrid, TriangleMesh, surface_nets};
use distill_gpu::{ExactSurface, Script};
use futures_lite::future::{block_on, poll_once};
use glam::{Vec2, Vec3};

use super::{
    gpu, made, sampled,
    scripts::{cuboid, turned_back},
};

/// The distance that the first step gets everywhere.
const BLANK: f32 = 20.0;

/// A grid of about 64 voxels along each side of a box around the origin.
fn grid(half: f32) -> SdfGrid {
    SdfGrid::fit(&Aabb::new(Vec3::splat(-half), Vec3::splat(half)), 64, 4).unwrap()
}

/// The usual mesh and the exact one of the surface that `steps` make on `grid`. `distance` is the
/// same surface, for the field that the grid holds.
fn meshes(steps: &[&str], grid: &SdfGrid, distance: impl Fn(Vec3) -> f32) -> [TriangleMesh; 2] {
    let scripts: Vec<_> = (steps.iter())
        .map(|step| Script::compile(step).unwrap_or_else(|e| panic!("{e}")))
        .collect();
    let values: Vec<_> = scripts.iter().map(|s| s.values(&[]).unwrap()).collect();
    let steps: Vec<_> = scripts.iter().zip(&values).collect();
    let field = sampled(grid, distance);

    let (device, queue) = gpu();
    let exact = made(ExactSurface::new(&device, &steps, grid, BLANK));
    let mesh = made(exact.mesh(&device, &queue, &field));
    let usual = surface_nets(&Field::sparse(&field));
    assert!(tree(&mesh).boundary().is_empty(), "the mesh has a hole");
    [usual, mesh]
}

/// The triangles of `mesh`, for finding the closest one quickly.
fn tree(mesh: &TriangleMesh) -> Bvh {
    let triangles: Vec<_> = mesh.iter_triangles().collect();
    Bvh::build(&triangles, 4).unwrap()
}

/// The average and the largest of `lengths`, in voxels.
fn mean_and_most(grid: &SdfGrid, lengths: impl Iterator<Item = f32>) -> (f32, f32) {
    let voxels: Vec<f32> = lengths.map(|length| length / grid.voxel_size).collect();
    let most = voxels.iter().copied().fold(0.0, f32::max);
    (voxels.iter().sum::<f32>() / voxels.len() as f32, most)
}

/// How far the middles of the triangles are from the surface, on average and at most, in voxels.
fn faces_off(mesh: &TriangleMesh, grid: &SdfGrid, distance: impl Fn(Vec3) -> f32) -> (f32, f32) {
    let off = mesh.iter_triangles().map(|t| distance(t.centroid()).abs());
    mean_and_most(grid, off)
}

/// How far `mesh` is from each of `points`, on average and at most, in voxels.
fn missed(mesh: &TriangleMesh, grid: &SdfGrid, points: &[Vec3]) -> (f32, f32) {
    let tree = tree(mesh);
    mean_and_most(
        grid,
        points.iter().map(|point| tree.closest_distance(*point)),
    )
}

/// Checks that every vertex of `mesh` lies on the surface.
fn assert_vertices_on(mesh: &TriangleMesh, grid: &SdfGrid, distance: impl Fn(Vec3) -> f32) {
    let off = mesh.positions.iter().map(|p| distance(*p).abs());
    let (_, most) = mean_and_most(grid, off);
    assert!(most < 1e-3, "a vertex is {most} voxels off");
}

/// The way that the tube points.
fn axis() -> Vec3 {
    Vec3::new(0.4, 1.0, 0.25).normalize()
}

/// Points on a circle around the axis, at `along` from the origin.
fn circle(radius: f32, along: f32) -> impl Iterator<Item = Vec3> {
    const POINTS: u16 = 1000;
    let u = axis().any_orthonormal_vector();
    let v = axis().cross(u);
    (0..POINTS).map(move |i| {
        let (sin, cos) = (f32::from(i) * std::f32::consts::TAU / f32::from(POINTS)).sin_cos();
        along * axis() + radius * (cos * u + sin * v)
    })
}

/// The distance to a tilted tube, with radii of 0.3 and 0.5 and a length of 0.8.
fn tube(p: Vec3) -> f32 {
    let along = p.dot(axis());
    let across = (p - along * axis()).length();
    let q = Vec2::new((across - 0.4).abs() - 0.1, along.abs() - 0.4);
    q.max_element().min(0.0) + q.max(Vec2::ZERO).length()
}

/// The tube as two steps: a cylinder, and a hole cut through it.
const TUBE: [&str; 2] = [
    "import distill::sdf::{cylinder, op_union};
     import distill::space::upright;
     override radius: f32 = 0.5;
     fn sdf(p: vec3<f32>, d: f32) -> f32 {
         let q = upright(p, vec3<f32>(0.0), vec3<f32>(0.4, 1.0, 0.25), 0.0);
         return op_union(d, cylinder(q, radius, 0.4));
     }",
    "import distill::sdf::{cylinder, op_difference};
     import distill::space::upright;
     override radius: f32 = 0.3;
     fn sdf(p: vec3<f32>, d: f32) -> f32 {
         let q = upright(p, vec3<f32>(0.0), vec3<f32>(0.4, 1.0, 0.25), 0.0);
         return op_difference(d, cylinder(q, radius, 1.0));
     }",
];

/// The curved, sharp edges of a tube are where the usual mesh is worst, and where a cell can miss
/// an edge that passes through its side.
#[test]
fn a_tubes_rims_are_sharp() {
    let grid = grid(0.7);
    let [usual, exact] = meshes(&TUBE, &grid, tube);
    let rims: Vec<Vec3> = [(0.3, 0.4), (0.3, -0.4), (0.5, 0.4), (0.5, -0.4)]
        .into_iter()
        .flat_map(|(radius, along)| circle(radius, along))
        .collect();
    let (before, _) = missed(&usual, &grid, &rims);
    let (mean, most) = missed(&exact, &grid, &rims);
    eprintln!("the rims are missed by {before} voxels, and now by {mean}, at most {most}");
    assert!(
        before > 0.2,
        "{before}: the usual mesh is no longer a comparison"
    );
    assert!(mean < 0.02 && most < 0.1, "{mean}, at most {most}");

    assert_vertices_on(&exact, &grid, tube);
    let (before, _) = faces_off(&usual, &grid, tube);
    let (mean, _) = faces_off(&exact, &grid, tube);
    assert!(mean < 0.25 * before, "{mean} and {before}");
}

/// The rim of a lens is so thin that it often passes through a cell without crossing its sides. A
/// cell beside it then has to place the vertex, or the rim has a notch there.
#[test]
fn a_thin_rim_has_no_notches() {
    // The lens is where two balls overlap.
    let (radius, apart) = (1.0f32, 0.85f32);
    let distance = |p: Vec3| {
        let ball = |side: f32| (p - side * apart * axis()).length() - radius;
        ball(1.0).max(ball(-1.0))
    };
    let script = "fn sdf(p: vec3<f32>, d: f32) -> f32 {
            let middle = 0.85 * normalize(vec3<f32>(0.4, 1.0, 0.25));
            return min(d, max(length(p - middle), length(p + middle)) - 1.0);
        }";
    let grid = grid(0.6);
    let [_, exact] = meshes(&[script], &grid, distance);
    let rim: Vec<Vec3> = circle((radius * radius - apart * apart).sqrt(), 0.0).collect();
    let (mean, most) = missed(&exact, &grid, &rim);
    eprintln!("the rim is missed by {mean} voxels, at most {most}");
    assert!(most < 0.1, "{mean}, at most {most}");
    assert_vertices_on(&exact, &grid, distance);
}

/// Where two balls almost touch or just overlap, both pass through the same cells. Triangles must
/// not be stretched between them.
#[test]
fn balls_that_nearly_touch_have_no_spikes() {
    let grid = grid(0.8);
    // In voxels. The grid cannot see a much narrower gap, and joins the balls there.
    for gap in [-0.3, 1.0] {
        let middle = (0.35 + 0.5 * gap * grid.voxel_size) * axis();
        let distance = |p: Vec3| (p - middle).length().min((p + middle).length()) - 0.35;
        let script = format!(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                let middle = vec3<f32>({}, {}, {});
                return min(d, min(length(p - middle), length(p + middle)) - 0.35);
            }}",
            middle.x, middle.y, middle.z
        );
        let [_, exact] = meshes(&[&script], &grid, distance);
        let (mean, most) = faces_off(&exact, &grid, distance);
        eprintln!("with a gap of {gap}, faces are off by {mean} voxels, at most {most}");
        assert!(most < 0.1, "{gap}: {mean}, at most {most}");
    }
}

/// An app stops making a mesh by dropping it, which only works where it pauses.
#[test]
fn making_a_mesh_pauses() {
    let grid = grid(0.7);
    let script = Script::compile(TUBE[0]).unwrap();
    let values = script.values(&[]).unwrap();
    let field = sampled(&grid, tube);
    let (device, queue) = gpu();
    let exact = made(ExactSurface::new(
        &device,
        &[(&script, &values)],
        &grid,
        BLANK,
    ));
    let making = exact.mesh(&device, &queue, &field);
    assert!(block_on(poll_once(making)).is_none(), "it never paused");
}

/// On flat faces with straight edges, triangles can lie exactly on the surface.
#[test]
fn a_tilted_box_is_exact() {
    let axis = Vec3::new(1.0, 2.0, 3.0).normalize();
    let half = Vec3::new(0.5, 0.35, 0.4);
    let distance = |p: Vec3| cuboid(turned_back(p, axis, 0.7), half);
    let script = "import distill::sdf::{box, op_union};
        import distill::space::rotate;
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            let q = rotate(p, normalize(vec3<f32>(1.0, 2.0, 3.0)), 0.7);
            return op_union(d, box(q, vec3<f32>(0.5, 0.35, 0.4)));
        }";
    let grid = grid(0.8);
    let [usual, exact] = meshes(&[script], &grid, distance);
    let (before, _) = faces_off(&usual, &grid, distance);
    let (mean, _) = faces_off(&exact, &grid, distance);
    eprintln!("faces are off by {before} voxels, and now by {mean}");
    assert!(mean < 1e-3, "{mean}");
    // A few triangles still cut across an edge, where flipping a single edge gains nothing.
    let cut = (exact.iter_triangles())
        .filter(|t| distance(t.centroid()).abs() > 0.02 * grid.voxel_size)
        .count();
    let share = cut as f32 / exact.triangles.len() as f32;
    assert!(share < 2e-3, "{cut} triangles are off");
    let corners: Vec<Vec3> = (0..8)
        .map(|i| {
            let side = |bit: u32| if i >> bit & 1 == 1 { 1.0 } else { -1.0 };
            turned_back(half * Vec3::new(side(0), side(1), side(2)), axis, -0.7)
        })
        .collect();
    let (_, most) = missed(&exact, &grid, &corners);
    eprintln!("the corners are missed by at most {most} voxels");
    assert!(most < 0.02, "{most}");
}

/// The grid rounds a sharp edge off whenever a step reads it between voxels. The exact surface is
/// then outside the grid's, and still has to be found.
#[test]
fn a_twisted_box_keeps_its_edges() {
    let grid = grid(0.85);
    let (half, tilt) = (
        Vec3::new(0.45, 0.6, 0.35),
        Vec3::new(1.0, 2.0, 3.0).normalize(),
    );
    let flat = |p: Vec3| cuboid(turned_back(p, tilt, 0.3), half);
    let first = "import distill::sdf::box;
        import distill::space::rotate;
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            let q = rotate(p, normalize(vec3<f32>(1.0, 2.0, 3.0)), 0.3);
            return min(d, box(q, vec3<f32>(0.45, 0.6, 0.35)));
        }";
    let twist = "import distill::script::sample_sdf;
        import distill::space::twist;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(twist(p, 0.8)); }";
    let held = sampled(&grid, flat);
    let [_, exact] = meshes(&[first, twist], &grid, |p| {
        Field::sparse(&held).sample(turned_back(p, Vec3::Y, 0.8 * p.y))
    });

    // Points along the box's twelve edges, twisted as the box is.
    let edges: Vec<Vec3> = (0..3)
        .flat_map(|axis| (0..4).map(move |side| (axis, side)))
        .flat_map(|(axis, side)| {
            (0..=200).map(move |i| {
                let mut p = Vec3::ZERO;
                p[axis] = i as f32 / 100.0 - 1.0;
                p[(axis + 1) % 3] = if side & 1 == 1 { 1.0 } else { -1.0 };
                p[(axis + 2) % 3] = if side & 2 == 2 { 1.0 } else { -1.0 };
                let q = turned_back(half * p, tilt, -0.3);
                turned_back(q, Vec3::Y, -0.8 * q.y)
            })
        })
        .collect();
    let (mean, most) = missed(&exact, &grid, &edges);
    eprintln!("the edges are missed by {mean} voxels, at most {most}");
    assert!(most < 0.1, "{mean}, at most {most}");
}

/// A step that reads the model somewhere else gets the exact distance there, not the grid's.
#[test]
fn a_step_that_moves_the_model_reads_the_step_before() {
    let middle = Vec3::new(0.21, -0.13, 0.08);
    let distance = |p: Vec3| (p - middle).length() - 0.5;
    let ball = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, length(p) - 0.5); }";
    let moved = "import distill::script::sample_sdf;
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            return sample_sdf(p - vec3<f32>(0.21, -0.13, 0.08));
        }";
    let grid = grid(0.8);
    let [_, exact] = meshes(&[ball, moved], &grid, distance);
    assert_vertices_on(&exact, &grid, distance);
}

/// The library's functions that read the model work on the exact distance too.
#[test]
fn a_step_that_asks_which_way_the_surface_faces_gets_the_exact_answer() {
    let grid = grid(0.8);
    let ball = |p: Vec3| p.length() - 0.5;
    // `surface_normal` measures over one voxel to each side.
    let normal = |p: Vec3| {
        let slope = Vec3::AXES.map(|axis| {
            let reach = grid.voxel_size * axis;
            ball(p + reach) - ball(p - reach)
        });
        Vec3::from(slope).normalize_or_zero()
    };
    let distance = |p: Vec3| ball(p) - 0.1 * normal(p).y;
    let first = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, length(p) - 0.5); }";
    let raised = "import distill::script::surface_normal;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1 * surface_normal(p).y; }";
    let [_, exact] = meshes(&[first, raised], &grid, distance);
    assert_vertices_on(&exact, &grid, distance);
}

/// Steps in front that do not touch a shape make no difference to it, however long they are. An AMD
/// driver used to compile long pipelines wrongly, and the mesh was then ragged along its edges.
#[test]
fn long_steps_before_a_shape_do_not_change_it() {
    let grid = grid(0.8);
    let (axis, half) = (
        Vec3::new(1.0, 2.0, 3.0).normalize(),
        Vec3::new(0.5, 0.35, 0.4),
    );
    let distance = |p: Vec3| cuboid(turned_back(p, axis, 0.7), half);
    let shape = "import distill::sdf::{box, op_union};
        import distill::space::rotate;
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            let q = rotate(p, normalize(vec3<f32>(1.0, 2.0, 3.0)), 0.7);
            return op_union(d, box(q, vec3<f32>(0.5, 0.35, 0.4)));
        }";
    // Rough, curved horns, far outside the grid.
    let rough = "import distill::pattern::cells;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.02 * cells(p / 0.1); }";
    let horns = "import distill::sdf::op_union;
        fn horn(q: vec3<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
            var best = 1e6;
            var before = a;
            for (var i = 1; i <= 16; i++) {
                let t = f32(i) / 16.0;
                let next = mix(mix(a, b, t), mix(b, c, t), t);
                let side = next - before;
                let h = clamp(dot(q.xy - before, side) / dot(side, side), 0.0, 1.0);
                let radius = mix(0.2, 0.02, pow((f32(i) - 1.0 + h) / 16.0, 1.15));
                best = min(best, length(vec3<f32>(q.xy - before - side * h, q.z * 1.1)) - radius);
                before = next;
            }
            return best / 1.1;
        }
        fn hand(q: vec3<f32>) -> f32 {
            let one = horn(q, vec2<f32>(5.0, 5.0), vec2<f32>(6.0, 7.0), vec2<f32>(4.0, 8.0));
            let two = horn(q, vec2<f32>(5.5, 4.0), vec2<f32>(6.5, 4.1), vec2<f32>(7.0, 5.0));
            let three = horn(q, vec2<f32>(4.0, 3.0), vec2<f32>(5.0, 2.8), vec2<f32>(5.5, 3.5));
            return min(one, min(two, three));
        }
        fn turned(p: vec3<f32>, by: f32) -> vec3<f32> {
            let q = vec3<f32>(abs(p.x), p.yz);
            return vec3<f32>(q.x * sin(by) + q.z * cos(by), q.y, q.x * cos(by) - q.z * sin(by));
        }
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            return op_union(d, min(hand(turned(p, 1.0)), hand(turned(p, 2.4))));
        }";
    let [_, alone] = meshes(&[shape], &grid, distance);
    let [_, after] = meshes(&[rough, horns, shape], &grid, distance);
    let (alone, _) = faces_off(&alone, &grid, distance);
    let (after, _) = faces_off(&after, &grid, distance);
    eprintln!("faces are off by {alone} voxels, and by {after} after long steps");
    assert!((after - alone).abs() < 1e-5, "{after} instead of {alone}");
}
