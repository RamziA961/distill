// Places the vertices of a mesh exactly on the surface that a pipeline's scripts describe, with
// sharp edges and corners. This is known as dual contouring.
//
// `field` gives the distance at any point. It is made from the scripts, by joining them into one
// function. No grid is read here, so nothing is lost between voxels.
//
// Each entry point works on a list of points:
//
// 1. `place` gets the lowest corner of each cell that the surface passes through. It finds where
//    the surface crosses the cell's edges, and which way it faces there. Each crossing gives a
//    plane that touches the surface. The cell's vertex goes to the point nearest to all of these
//    planes: on a flat face that is the face itself, and at an edge or a corner it is where the
//    faces meet.
// 2. `settle` moves each point the last bit onto the surface.
// 3. `measure` tells which way the surface faces at each point, and how far off the point is.
//
// `settle` is a pass of its own for a reason. In one pass with `place`, some long pipelines came
// out up to a voxel off on an AMD GPU, although the same code was right on its own.

import step::field::field;

// The width of a voxel, in model units.
@group(0) @binding(0)
var<uniform> voxel: f32;

// The points, in model units. What the fourth number means depends on the entry point.
@group(0) @binding(1)
var<storage, read_write> points: array<vec4<f32>>;

// The most times that `settle` moves a point.
const MOVES: u32 = 12u;

// How close to the surface is close enough, in voxels.
const SETTLED: f32 = 1e-4;

// How the distance changes at `p` along each axis. It points out of the solid.
fn slope(p: vec3<f32>) -> vec3<f32> {
    let h = 0.02 * voxel;
    let x = vec3<f32>(h, 0.0, 0.0);
    return vec3<f32>(
        field(p + x) - field(p - x),
        field(p + x.yxz) - field(p - x.yxz),
        field(p + x.yzx) - field(p - x.yzx),
    ) / (2.0 * h);
}

// Moves each point onto the surface, with Newton's method along the slope. A point never moves by
// more than a voxel, and stays where it was closest.
@compute @workgroup_size(64)
fn settle(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) {
        return;
    }
    let start = points[id.x].xyz;
    var p = start;
    var best = start;
    var best_off = 1e20;
    for (var i = 0u; i <= MOVES; i++) {
        let d = field(p);
        let g = slope(p);
        let steep = max(length(g), 1e-6);
        let off = abs(d) / steep;
        if (off < best_off) {
            best = p;
            best_off = off;
        }
        if (off < SETTLED * voxel) { break; }
        p -= clamp(d / steep, -0.5 * voxel, 0.5 * voxel) * g / steep;
        let moved = p - start;
        p = start + moved * min(1.0, voxel / max(length(moved), 1e-20));
    }
    points[id.x] = vec4<f32>(best, 0.0);
}

// Replaces each point with the slope there. The fourth number becomes how far the point is from the
// surface, in model units.
@compute @workgroup_size(64)
fn measure(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) {
        return;
    }
    let p = points[id.x].xyz;
    let g = slope(p);
    points[id.x] = vec4<f32>(g, abs(field(p)) / max(length(g), 1e-6));
}

// The corner of a cell with this number, if the cell's sides are 1. Bit 0 is +x, bit 1 is +y and
// bit 2 is +z.
fn corner(i: u32) -> vec3<f32> {
    return vec3<f32>(vec3<u32>(i, i >> 1u, i >> 2u) & vec3<u32>(1u));
}

struct Eigenvectors {
    vectors: mat3x3<f32>,
    // How firmly the matrix holds each one: its eigenvalue.
    values: vec3<f32>,
}

const IDENTITY = mat3x3<f32>(1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0);

// The eigenvectors of a symmetric matrix, by Jacobi's method. Each turn makes one pair of axes
// independent of each other, and five rounds over the three pairs are enough for a float.
fn eigenvectors(matrix: mat3x3<f32>) -> Eigenvectors {
    var m = matrix;
    var vectors = IDENTITY;
    for (var turn = 0u; turn < 15u; turn++) {
        // The pairs are 0 and 1, 0 and 2, and 1 and 2.
        let r = turn % 3u;
        let i = select(0u, 1u, r == 2u);
        let j = select(2u, 1u, r == 0u);
        if (abs(m[i][j]) < 1e-9) { continue; }
        let theta = (m[j][j] - m[i][i]) / (2.0 * m[i][j]);
        let t = select(-1.0, 1.0, theta >= 0.0) / (abs(theta) + sqrt(theta * theta + 1.0));
        let c = 1.0 / sqrt(t * t + 1.0);
        let s = t * c;
        var rotation = IDENTITY;
        rotation[i][i] = c;
        rotation[j][j] = c;
        rotation[j][i] = s;
        rotation[i][j] = -s;
        m = transpose(rotation) * m * rotation;
        vectors = vectors * rotation;
    }
    return Eigenvectors(vectors, vec3<f32>(m[0][0], m[1][1], m[2][2]));
}

// Replaces the lowest corner of each cell with the cell's vertex. The fourth number is negative if
// the surface crosses none of the cell's edges, and the point then stays as it was.
@compute @workgroup_size(64)
fn place(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) {
        return;
    }
    let low = points[id.x].xyz;
    let size = voxel;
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
    let axes = eigenvectors(m);
    let vectors = axes.vectors;
    let values = axes.values;
    let largest = max(values.x, max(values.y, values.z));
    // Start from the middle of the crossings. Add one direction at a time, the firmest first,
    // for as long as the vertex stays in its cell: one for a face, two for an edge, three for a
    // corner, which may also be in the next cell.
    var used = vec3<bool>(false);
    var firmest = 0u;
    var vertex = mass;
    var sum = mass;
    for (var rank = 0u; rank < 3u; rank++) {
        var next = 3u;
        for (var i = 0u; i < 3u; i++) {
            if (!used[i] && (next == 3u || values[i] > values[next])) { next = i; }
        }
        if (values[next] < 0.02 * largest) { break; }
        used[next] = true;
        if (rank == 0u) { firmest = next; }
        sum += vectors[next] * dot(vectors[next], right) / values[next];
        if (all(sum >= vec3<f32>(-0.001)) && all(sum <= vec3<f32>(1.001))) {
            vertex = sum;
        } else if (rank == 1u) {
            // The nearest point of the edge is outside the cell. Slide along the edge, back into
            // the cell if it passes through it.
            let along = cross(vectors[firmest], vectors[next]);
            let safe = select(along, vec3<f32>(1e-9), abs(along) < vec3<f32>(1e-9));
            let one = -sum / safe;
            let other = (1.0 - sum) / safe;
            let low_t = min(one, other);
            let high_t = max(one, other);
            let first = max(low_t.x, max(low_t.y, low_t.z));
            let last = min(high_t.x, min(high_t.y, high_t.z));
            if (first <= last) { vertex = sum + along * clamp(0.0, first, last); }
        } else if (rank == 2u && all(abs(sum - 0.5) < vec3<f32>(1.5))) {
            // The tip of a corner is in the next cell. The surface can cross that cell's edges on
            // only two of the three faces, so only this cell knows where the tip is.
            vertex = sum;
        }
    }
    points[id.x] = vec4<f32>(low + size * vertex, 0.0);
}
