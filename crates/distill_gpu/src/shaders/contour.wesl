// Places the vertices of a mesh exactly on the surface that a pipeline's scripts describe, with
// sharp edges and corners. This is known as dual contouring.
//
// `field` gives the distance at any point. It is made from the scripts, by joining them into one
// function, so nothing is lost between voxels. If some steps could not be joined, it starts from
// their stored result, which it reads through group 0.
//
// Each entry point works on a list of points:
//
// 1. `place` gets the lowest corner of a cell, and places the vertex of one sheet: a connected piece
//    of the surface in that cell. It finds where the surface crosses the cell's edges, and which way
//    it faces there, but leaves out the edges that other sheets cross. Each crossing gives a plane
//    that touches the surface. The vertex goes to the point nearest to all of these planes: on a
//    flat face that is the face itself, and at an edge or a corner it is where the faces meet.
// 2. `settle` moves each point the last bit onto the surface.
// 3. `measure` tells which way the surface faces at each point, and how far off the point is.
//
// `settle` is a pass of its own for a reason. In one pass with `place`, some long pipelines came
// out up to a voxel off on an AMD GPU, although the same code was right on its own.

import step::field::field;

// The width of a voxel, in model units.
@group(1) @binding(0)
var<uniform> voxel: f32;

// The points, in model units. What the fourth number means depends on the entry point.
@group(1) @binding(1)
var<storage, read_write> points: array<vec4<f32>>;

// How far to each side the slope is measured, in voxels. Much less, and the distances are too alike
// for a float to tell apart. Much more, and it takes in the other side of a sharp edge.
const SLOPE_REACH: f32 = 0.02;

// How often the stretch in which the surface crosses an edge is halved. This finds the crossing to
// within a sixty-thousandth of a voxel.
const HALVINGS: u32 = 16u;

// How firmly the crossings must hold a direction for it to count, compared with the firmest one. On
// a curved surface they face slightly different ways, which is not a sharp edge.
const LEAST_FIRMNESS: f32 = 0.02;

// How far outside its cell a vertex may be because of rounding, in voxels.
const ROUNDING: f32 = 0.001;

// How far from the middle of a cell its sharp edge or the tip of its corner may be, in voxels. This
// takes in the cells around it.
const REACH: f32 = 1.5;

// The most times that `settle` moves a point.
const MOVES: u32 = 12u;

// How close to the surface is close enough, in voxels.
const SETTLED: f32 = 1e-4;

// How the distance changes at `p` along each axis. It points out of the solid.
//
// This calls `field` in a loop, and not once for each side. The compiler copies all of a pipeline's
// steps to wherever `field` is called. With six copies next to each other, an AMD driver compiled
// long pipelines wrongly, and the slope was far off.
fn slope(p: vec3<f32>) -> vec3<f32> {
    let h = SLOPE_REACH * voxel;
    var change = vec3<f32>(0.0);
    for (var i = 0u; i < 6u; i++) {
        let side = select(1.0, -1.0, (i & 1u) == 1u);
        var offset = vec3<f32>(0.0);
        offset[i / 2u] = side * h;
        change[i / 2u] += side * field(p + offset);
    }
    return change / (2.0 * h);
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
        // Where the field is flatter than a true distance, this would go too far in one move.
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

// Where a sheet of the surface crosses the edges of a cell, and which way it faces there. The
// points are relative to the cell, whose sides are 1.
struct Crossings {
    points: array<vec3<f32>, 12>,
    normals: array<vec3<f32>, 12>,
    count: u32,
}

// Finds the crossings of a sheet in the cell whose lowest corner is `low`. `others` has a bit for
// each edge that the cell's other sheets cross. It mirrors `distill_core::Sheet::others`, so the
// loops must come to the edges in the same order.
//
// Those are known from the grid, which rounds sharp edges off when a step reads it between voxels.
// The exact surface can then cross more edges, and all of them count.
fn crossings_of(low: vec3<f32>, others: u32) -> Crossings {
    var solid: array<bool, 8>;
    for (var i = 0u; i < 8u; i++) {
        solid[i] = field(low + voxel * corner(i)) < 0.0;
    }
    var found: Crossings;
    var edge = 0u;
    for (var axis = 0u; axis < 3u; axis++) {
        for (var i = 0u; i < 8u; i++) {
            let j = i | (1u << axis);
            if (i == j) { continue; }
            let is_of_other = extractBits(others, edge, 1u) == 1u;
            edge++;
            if (is_of_other || solid[i] == solid[j]) { continue; }
            let inside = corner(select(j, i, solid[i]));
            let outside = corner(select(i, j, solid[i]));
            let at = crossing(low, inside, outside);
            let g = slope(low + voxel * at);
            found.points[found.count] = at;
            found.normals[found.count] = g / max(length(g), 1e-6);
            found.count++;
        }
    }
    return found;
}

// Where the surface passes between two corners of the cell at `low`, one in the solid and one out
// of it.
fn crossing(low: vec3<f32>, inside: vec3<f32>, outside: vec3<f32>) -> vec3<f32> {
    var a = inside;
    var b = outside;
    for (var i = 0u; i < HALVINGS; i++) {
        let middle = 0.5 * (a + b);
        if (field(low + voxel * middle) < 0.0) { a = middle; } else { b = middle; }
    }
    return 0.5 * (a + b);
}

// The point nearest to the planes that touch the surface at the crossings, relative to the cell.
//
// It starts from the middle of the crossings, and adds one direction at a time, the firmest first,
// for as long as the vertex stays in its cell: one for a face, two for an edge, three for a corner.
// If an edge or the tip of a corner is just outside, the vertex goes there all the same. The next
// cell may not know of it, because the faces can meet in a cell without all of them crossing its
// sides. The edge would then have a notch.
fn vertex_of(crossings: Crossings) -> vec3<f32> {
    // Only a variable can be indexed by a number that changes.
    var found = crossings;
    var mass = vec3<f32>(0.0);
    for (var i = 0u; i < found.count; i++) {
        mass += found.points[i];
    }
    mass /= f32(found.count);

    var m = mat3x3<f32>();
    var right = vec3<f32>(0.0);
    for (var i = 0u; i < found.count; i++) {
        let n = found.normals[i];
        m += mat3x3<f32>(n * n.x, n * n.y, n * n.z);
        right += n * dot(n, found.points[i] - mass);
    }
    let axes = eigenvectors(m);
    let vectors = axes.vectors;
    let values = axes.values;
    let largest = max(values.x, max(values.y, values.z));

    var used = vec3<bool>(false);
    var firmest = 0u;
    var vertex = mass;
    var sum = mass;
    for (var rank = 0u; rank < 3u; rank++) {
        var next = 3u;
        for (var i = 0u; i < 3u; i++) {
            if (!used[i] && (next == 3u || values[i] > values[next])) { next = i; }
        }
        if (values[next] < LEAST_FIRMNESS * largest) { break; }
        used[next] = true;
        if (rank == 0u) { firmest = next; }
        sum += vectors[next] * dot(vectors[next], right) / values[next];
        let off_middle = abs(sum - 0.5);
        let is_near = all(off_middle < vec3<f32>(REACH));
        if (all(off_middle <= vec3<f32>(0.5 + ROUNDING))) {
            vertex = sum;
        } else if (rank == 1u) {
            // This point of the edge is outside the cell, but another may be inside.
            let along = cross(vectors[firmest], vectors[next]);
            vertex = slide_into_cell(sum, along, select(vertex, sum, is_near));
        } else if (rank == 2u && is_near) {
            vertex = sum;
        }
    }
    return vertex;
}

// Moves `point`, which is outside the cell, to where the line through it along `along` enters the
// cell. Returns `otherwise` if the line misses the cell.
fn slide_into_cell(point: vec3<f32>, along: vec3<f32>, otherwise: vec3<f32>) -> vec3<f32> {
    // Do not divide by zero where the line runs along a side of the cell.
    let safe = select(along, vec3<f32>(1e-9), abs(along) < vec3<f32>(1e-9));
    let one = -point / safe;
    let other = (1.0 - point) / safe;
    let enters = min(one, other);
    let leaves = max(one, other);
    let first = max(enters.x, max(enters.y, enters.z));
    let last = min(leaves.x, min(leaves.y, leaves.z));
    if (first > last) {
        return otherwise;
    }
    return point + along * clamp(0.0, first, last);
}

// Replaces the lowest corner of each cell with the vertex of a sheet in it. The fourth number is
// which edges the cell's other sheets cross. It becomes negative if the surface crosses none of the
// rest, and the point then stays as it was.
@compute @workgroup_size(64)
fn place(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) {
        return;
    }
    let low = points[id.x].xyz;
    let crossings = crossings_of(low, u32(points[id.x].w));
    if (crossings.count == 0u) {
        points[id.x].w = -1.0;
        return;
    }
    points[id.x] = vec4<f32>(low + voxel * vertex_of(crossings), 0.0);
}
