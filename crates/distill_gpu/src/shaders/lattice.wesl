// Lattices: rods and walls that repeat without end, to fill a model with or to make one of.
// Each is a distance, taken at `p`, repeats every `cell` and is `thickness` thick, all in model
// units. Keep the part of it that is inside a shape:
//
//     return op_intersection(d, rods(p, 0.3, 0.04));
//
// `op_intersection` is in `distill::sdf`. A rod or wall needs about four voxels to hold together.

import package::pattern::to_hexagon_edge;

/// Rods from corner to corner of cubes `cell` wide, crossing at the corners and the middle. They
/// rise at about 35 degrees, so none lies flat. The space between them is all one.
///
/// ```
/// // Make the whole model of rods.
/// return max(d, rods(p, 0.3, 0.04));
/// ```
fn rods(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    // Mirrored into an eighth of the cube about the nearest crossing, where there is one rod.
    let q = from_corner(p, cell);
    let along = vec3<f32>((q.x + q.y + q.z) / 3.0);
    return length(q - along) - 0.5 * thickness;
}

/// Rods along the edges of cubes `cell` wide: x, y and z. It takes the least material, and is
/// stiff when pushed along one of them but leans over when pushed aslant. Two in three lie
/// flat. The space between them is all one.
///
/// ```
/// // Make the whole model of a grid.
/// return max(d, grid(p, 0.3, 0.04));
/// ```
fn grid(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    let q = from_corner(p, cell);
    let nearest = min(length(q.xy), min(length(q.yz), length(q.zx)));
    return nearest - 0.5 * thickness;
}

/// Rods in triangles, from the corners of cubes `cell` wide to the middles of their sides, and
/// between those. Stiff and strong whichever way it is pushed, for about five times the material
/// of `grid`. One in three lies flat. The space between them is all one.
///
/// ```
/// // Make the whole model of triangles.
/// return max(d, octet(p, 0.4, 0.03));
/// ```
fn octet(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    let q = from_corner(p, cell);
    let nearest = min(octet_rods(q, cell), min(octet_rods(q.yzx, cell), octet_rods(q.zxy, cell)));
    return nearest - 0.5 * thickness;
}

// The distance to the two rods that run level in xy, in the eighth of a cube from its corner.
fn octet_rods(q: vec3<f32>, cell: f32) -> f32 {
    let from_corner = vec2<f32>((q.x - q.y) * 0.70710678, q.z);
    let between_sides = vec2<f32>((q.x + q.y - 0.5 * cell) * 0.70710678, 0.5 * cell - q.z);
    return min(length(from_corner), length(between_sides));
}

/// A gyroid: one curved wall, without edges or flat ceilings, stiff whichever way it is pushed.
/// It parts the space in two, neither of which leads to the other.
///
/// ```
/// // Make the whole model of a gyroid.
/// return max(d, gyroid(p, 0.3, 0.03));
/// ```
fn gyroid(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    let turn = 6.28318531 / cell;
    let s = sin(turn * p);
    let c = cos(turn * p);
    // Going away from the wall, the height rises as a sine does and the slope falls as its
    // cosine, so the angle they make is how far away it is.
    let height = dot(s, c.yzx);
    let slope = length(c * c.yzx - s * s.zxy);
    return atan2(abs(height), slope) / turn - 0.5 * thickness;
}

/// A honeycomb: the walls of six-sided tubes along y, `cell` from one tube's middle to the
/// next. Very stiff along the tubes. Each tube is a space of its own, closed off wherever its
/// ends are. For tubes along x, pass `p.yxz`, and along z, `p.xzy`.
///
/// ```
/// // Make the whole model of upright tubes.
/// return max(d, honeycomb(p, 0.3, 0.03));
/// ```
fn honeycomb(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    return cell * to_hexagon_edge(p.xz / cell) - 0.5 * thickness;
}

// How far `p` is along each axis from the nearest corner of cubes `cell` wide.
fn from_corner(p: vec3<f32>, cell: f32) -> vec3<f32> {
    return abs(p - cell * round(p / cell));
}
