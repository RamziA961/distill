// Lattices: rods and walls that repeat without end, to fill a model with or to make one of.
// Each is a distance, taken at `p`, repeats every `cell` and is `thickness` thick, all in model
// units. Keep the part of it that is inside a shape:
//
//     return op_intersection(d, rods(p, 0.3, 0.04));
//
// `op_intersection` is in `distill::sdf`. A rod or wall needs about four voxels to hold together.
// `web` is the one that does not repeat: it follows a surface.

import package::pattern::{cell_middle, to_hexagon_edge};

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

/// Round strands `thickness` thick just under a surface, along the edges of irregular cells about
/// `cell` wide, and nothing behind them: a Voronoi web, as of bone or a dragonfly's wing. `p` is
/// `d` from the surface, which faces `normal` there. A `rounding` of 0 leaves the holes with
/// corners, and 1 makes them nearly round.
///
/// ```
/// // Make a web of the whole model.
/// return web(p, d, surface_normal(p), 0.3, 0.04, 0.5);
/// ```
fn web(
    p: vec3<f32>,
    d: f32,
    normal: vec3<f32>,
    cell: f32,
    thickness: f32,
    rounding: f32,
) -> f32 {
    // How far it is outside the surface moved in by a strand's radius, where their middles lie.
    let outside = d + 0.5 * thickness;
    let to_edge = cell * to_cell_edge((p - outside * normal) / cell, normal, 0.4 * rounding);
    return length(vec2<f32>(outside, max(to_edge, 0.0))) - 0.5 * thickness;
}

// How far `p` is from the edge of its cell, along a flat surface that faces `normal`: of the
// points nearer to one cell's middle than to any other, middles being about 1 apart. Corners
// are rounded where a second edge is within `rounding` of the nearest.
fn to_cell_edge(p: vec3<f32>, normal: vec3<f32>, rounding: f32) -> f32 {
    let first = vec3<i32>(floor(p)) - 1;
    var middles: array<vec3<f32>, 27>;
    var own = 0;
    for (var i = 0; i < 27; i++) {
        middles[i] = cell_middle(first + vec3<i32>(i % 3, (i / 3) % 3, i / 9)) - p;
        if dot(middles[i], middles[i]) < dot(middles[own], middles[own]) {
            own = i;
        }
    }
    var nearest = 1e6;
    var second = 1e6;
    for (var i = 0; i < 27; i++) {
        if i == own {
            continue;
        }
        // To the plane halfway between the two, not straight but along the surface: strands are
        // as wide where that plane meets it aslant.
        let across = middles[i] - middles[own];
        let along = across - normal * dot(across, normal);
        let half_way = 0.5 * dot(middles[i] + middles[own], across);
        let edge = half_way / max(length(along), 1e-6);
        second = min(second, max(nearest, edge));
        nearest = min(nearest, edge);
    }
    // Only where two edges are about as near, so a strand is no wider between its ends.
    let by_corner = max(rounding - (second - nearest), 0.0);
    return nearest - 0.25 * by_corner * by_corner / max(rounding, 1e-6);
}

// How far `p` is along each axis from the nearest corner of cubes `cell` wide.
fn from_corner(p: vec3<f32>, cell: f32) -> vec3<f32> {
    return abs(p - cell * round(p / cell));
}
