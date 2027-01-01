// Lattices: rods and walls that repeat without end. Use them to fill a model, or to make a whole
// model from. Each function returns the distance at `p` to a lattice that repeats every `cell`
// and is `thickness` thick, all in model units. Keep only the part of it that is inside a shape:
//
//     return op_intersection(d, rods(p, 0.3, 0.04));
//
// `op_intersection` is in `distill::sdf`. A rod or wall must be about four voxels thick to hold
// together. `web` is the only one that does not repeat, as it follows a surface.

import package::pattern::{cell_middle, to_hexagon_edge};

/// Diagonal rods that join the corners of cubes `cell` wide, and cross at the corners and in the
/// middle. They rise at about 35 degrees, so none of them lies flat. The space between them is
/// all connected.
///
/// ```
/// // Make the whole model of rods.
/// return max(d, rods(p, 0.3, 0.04));
/// ```
fn rods(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    // By symmetry, only an eighth of the cube has to be looked at: the part around the nearest
    // crossing, which has a single rod.
    let q = from_corner(p, cell);
    let along = vec3<f32>((q.x + q.y + q.z) / 3.0);
    return length(q - along) - 0.5 * thickness;
}

/// Rods along the edges of cubes `cell` wide, in the directions x, y and z. This takes the least
/// material. It is stiff when pushed along one of those directions, but leans over when pushed
/// diagonally. Two thirds of the rods lie flat. The space between them is all connected.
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

/// Rods in triangles. They join the corners of cubes `cell` wide to the middles of the cubes'
/// sides, and those middles to each other. This is stiff and strong in every direction, but
/// takes about five times the material of `grid`. One third of the rods lie flat. The space
/// between them is all connected.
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

// The distance to the two rods that lie level in the xy plane, within the eighth of a cube at
// its corner.
fn octet_rods(q: vec3<f32>, cell: f32) -> f32 {
    let from_corner = vec2<f32>((q.x - q.y) * 0.70710678, q.z);
    let between_sides = vec2<f32>((q.x + q.y - 0.5 * cell) * 0.70710678, 0.5 * cell - q.z);
    return min(length(from_corner), length(between_sides));
}

/// A gyroid: a single curved wall without edges or flat ceilings, which is equally stiff in
/// every direction. It divides the space into two parts that are not connected to each other.
///
/// ```
/// // Make the whole model of a gyroid.
/// return max(d, gyroid(p, 0.3, 0.03));
/// ```
fn gyroid(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    let turn = 6.28318531 / cell;
    let s = sin(turn * p);
    let c = cos(turn * p);
    // Moving away from the wall, the height rises like a sine and the slope falls like the
    // matching cosine. The angle between the two is therefore the distance from the wall.
    let height = dot(s, c.yzx);
    let slope = length(c * c.yzx - s * s.zxy);
    return atan2(abs(height), slope) / turn - 0.5 * thickness;
}

/// A honeycomb: the walls of six-sided tubes along y, with `cell` from the middle of one tube to
/// the next. It is very stiff along the tubes. Each tube is a separate space, which is closed if
/// both its ends are. For tubes along x, pass `p.yxz`, and for tubes along z, `p.xzy`.
///
/// ```
/// // Make the whole model of upright tubes.
/// return max(d, honeycomb(p, 0.3, 0.03));
/// ```
fn honeycomb(p: vec3<f32>, cell: f32, thickness: f32) -> f32 {
    return cell * to_hexagon_edge(p.xz / cell) - 0.5 * thickness;
}

/// A Voronoi web, like the inside of a bone or a dragonfly's wing. Round strands, `thickness`
/// thick, run just under a surface, along the edges of irregular cells about `cell` wide. There
/// is nothing behind them. `p` is a point at distance `d` from the surface, and `normal` is the
/// direction that the surface faces there. With a `rounding` of 0 the holes have corners, and
/// with 1 they are nearly round.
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
    // The middles of the strands lie half a strand's thickness below the surface. This is how
    // far `p` is outside that depth.
    let outside = d + 0.5 * thickness;
    let to_edge = cell * to_cell_edge((p - outside * normal) / cell, normal, 0.4 * rounding);
    return length(vec2<f32>(outside, max(to_edge, 0.0))) - 0.5 * thickness;
}

// How far `p` is from the edge of its cell, measured along a flat surface that faces `normal`. A
// cell is all the points that are closer to its middle than to any other, and the middles are
// about 1 apart. Where a second edge is within `rounding` of the nearest one, the corner between
// them is rounded.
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
        // This is the distance to the plane halfway between the two middles, measured along the
        // surface instead of straight to the plane. The strands then have the same width even
        // where the plane meets the surface at a slant.
        let across = middles[i] - middles[own];
        let along = across - normal * dot(across, normal);
        let half_way = 0.5 * dot(middles[i] + middles[own], across);
        let edge = half_way / max(length(along), 1e-6);
        second = min(second, max(nearest, edge));
        nearest = min(nearest, edge);
    }
    // This only applies where two edges are about equally close, so that a strand is not made
    // wider between its ends.
    let by_corner = max(rounding - (second - nearest), 0.0);
    return nearest - 0.25 * by_corner * by_corner / max(rounding, 1e-6);
}

// How far `p` is along each axis from the nearest corner of cubes `cell` wide.
fn from_corner(p: vec3<f32>, cell: f32) -> vec3<f32> {
    return abs(p - cell * round(p / cell));
}
