// Patterns for a surface. Each function returns a height from 0 to 1 at a point. Use it to raise
// the surface, to press it in, or to choose between two things.
//
// To raise a pattern by `depth`, subtract it. To press it in, add it:
//
//     return d - depth * cells(p / size);
//
// `wood` and `cells` fill all of space, so they can be used directly on a surface of any shape.
// The others are flat patterns, which repeat every 1 along x and have to be laid on the surface:
//
// - `around` wraps a pattern round the y axis, for a model that goes round it.
// - `around_egg` does the same for a model that narrows to a point.
// - `distill::space::onto` places a pattern on one side of a model.
// - `facing` helps to cover any other shape. The pattern is laid on from three sides, which are
//   blended by the direction that the surface faces.
//
// This covers any shape from three sides:
//
//     let w = facing(surface_normal(p));
//     let q = p / size;
//     let height = w.x * weave(q.zy) + w.y * weave(q.xz) + w.z * weave(q.xy);
//     return d - depth * height;
//
// `surface_normal` is in `distill::script`. A pattern is only sharp if its smallest parts are
// several voxels wide. It makes the field steeper than a true distance, as any displacement
// does, and more so as `depth / size` grows. So hollow and cut the model first, and add the
// pattern last.

import package::noise::{hash, value_noise};

const TAU: f32 = 6.28318530718;

/// Growth rings around the y axis, one for each unit, and uneven as in real wood. Each ring
/// rises slowly and falls off quickly. A trunk along y shows grain down its sides and rings on
/// its ends. To put the middle of the trunk at `c`, use `wood((p - c) / size)`.
///
/// ```
/// // Grain raised by 0.02, its rings 0.1 apart.
/// return d - 0.02 * wood(p / 0.1);
/// ```
fn wood(p: vec3<f32>) -> f32 {
    let wander = 0.5 * value_noise(vec3<f32>(p.x, 0.2 * p.y, p.z) * 0.5);
    let ring = fract(length(p.xz) + wander);
    return min(ring / 0.8, (1.0 - ring) / 0.2);
}

/// Pebbles about one unit wide with creases between them, all different, as in coarse leather.
/// Pressed in instead of raised, they become hollows with ridges between them, as in hammered
/// metal.
///
/// ```
/// // Leather, its pebbles 0.1 wide and raised by 0.02.
/// return d - 0.02 * cells(p / 0.1);
/// ```
fn cells(p: vec3<f32>) -> f32 {
    // A pebble whose cell is further away than the direct neighbours cannot have its middle
    // closer than this.
    const FURTHEST: f32 = 1.15;
    let cell = vec3<i32>(floor(p));
    var nearest = FURTHEST;
    var second = FURTHEST;
    for (var i = 0; i < 27; i++) {
        let c = cell + vec3<i32>(i % 3, (i / 3) % 3, i / 9) - 1;
        let away = distance(p, cell_middle(c));
        second = min(second, max(nearest, away));
        nearest = min(nearest, away);
    }
    // The slope is steepest at the creases, and the top is round.
    let from_crease = min(second - nearest, 1.0);
    return from_crease * (2.0 - from_crease);
}

// A random point in the cube that is 1 wide and starts at `cell`. It is never near the sides of
// the cube.
fn cell_middle(cell: vec3<i32>) -> vec3<f32> {
    let random = vec3<f32>(
        hash(cell),
        hash(cell + vec3<i32>(1031, 0, 0)),
        hash(cell + vec3<i32>(0, 2053, 0)),
    );
    return vec3<f32>(cell) + 0.15 + 0.7 * random;
}

/// Six-sided tiles one unit wide, with corners pointing along y, and grooves `gap` wide between
/// them.
///
/// ```
/// // Tiles 0.2 wide on the sides facing along z.
/// return d - 0.02 * hexagons(p.xy / 0.2, 0.1);
/// ```
fn hexagons(q: vec2<f32>, gap: f32) -> f32 {
    return smoothstep(0.0, max(0.5 * gap, 1e-4), to_hexagon_edge(q));
}

// How far `q` is from the edge of its tile. The tiles have six sides, are 1 wide, and have
// corners pointing along y.
fn to_hexagon_edge(q: vec2<f32>) -> f32 {
    // The middles of the tiles lie on two grids, which are offset from each other by half a
    // step.
    const SPACING: vec2<f32> = vec2<f32>(1.0, 1.73205080757);
    let a = q - SPACING * round(q / SPACING);
    let b = q - SPACING * (floor(q / SPACING) + 0.5);
    let from_middle = abs(select(b, a, dot(a, a) < dot(b, b)));
    return 0.5 - max(from_middle.x, dot(from_middle, vec2<f32>(0.5, 0.86602540378)));
}

/// Four-sided points in a diamond pattern, each one unit wide and tall, as on the grip of a
/// tool.
///
/// ```
/// // A grip round a handle about 0.5 thick that stands along y.
/// return d - 0.02 * knurl(around(p, 40.0, 0.25));
/// ```
fn knurl(q: vec2<f32>) -> f32 {
    let ridges = abs(fract(vec2<f32>(q.x + q.y, q.x - q.y)) - 0.5) * 2.0;
    return min(ridges.x, ridges.y);
}

/// Round strands that pass over and under each other, with two in each direction for every unit.
///
/// ```
/// // Cloth over the whole model, laid on it from three sides.
/// let sides = facing(surface_normal(p));
/// let q = p / 0.2;
/// let height = sides.x * weave(q.zy) + sides.y * weave(q.xz) + sides.z * weave(q.xy);
/// return d - 0.02 * height;
/// ```
fn weave(q: vec2<f32>) -> f32 {
    let s = 2.0 * q;
    let strand = floor(s);
    let round_across = cos(0.5 * TAU * (s - strand - 0.5));
    // Some strands run along y in columns, and others along x in rows. Each is on top where the
    // other is below.
    let along = cos(0.5 * TAU * (s.yx - 0.5 + strand));
    let over = 0.5 + vec2<f32>(0.5, -0.5) * along;
    return max(round_across.x * over.x, round_across.y * over.y);
}

/// Overlapping round scales, as on a fish or a roof. They are one unit wide, in rows half a unit
/// apart, with their tips towards -y. They are highest at the tips.
///
/// ```
/// // Scales round a body about 1 thick that stands along y.
/// return d - 0.03 * scales(around(p, 24.0, 0.5));
/// ```
fn scales(q: vec2<f32>) -> f32 {
    // Two rows can cover this point: the upper one, whose tips may not reach it, and the one
    // below it.
    let row = floor(2.0 * q.y) + 1.0;
    let upper = scale(q, row);
    let lower = scale(q, row - 1.0);
    return mix(lower.x * lower.y, upper.x, upper.y);
}

// The scale of `row` at `q`. The first value is its height. The second goes from 0 past its edge
// to 1 on the scale.
fn scale(q: vec2<f32>, row: f32) -> vec2<f32> {
    let x = q.x - 0.5 * row;
    let from_middle = vec2<f32>(x - round(x), q.y - 0.5 * row);
    let to_edge = 0.5 - length(vec2<f32>(from_middle.x, min(from_middle.y, 0.0)));
    return vec2<f32>(clamp(0.5 - from_middle.y, 0.0, 1.0), smoothstep(0.0, 0.1, to_edge));
}

/// The position on a flat pattern for point `p`, when the pattern is wrapped round the y axis.
/// `repeats` is how many times the pattern repeats on the way round, and must be a whole number
/// for the ends to meet. The pattern keeps its proportions on a surface `radius` from the axis,
/// and is stretched along x further out. On flat ends it turns into streaks that run towards the
/// axis, so leave those plain, as in the example.
///
/// ```
/// // A grip round a handle, its flat ends left plain.
/// let sides = 1.0 - facing(surface_normal(p)).y;
/// return d - 0.02 * sides * knurl(around(p, 40.0, 0.25));
/// ```
fn around(p: vec3<f32>, repeats: f32, radius: f32) -> vec2<f32> {
    let count = max(round(repeats), 1.0);
    return vec2<f32>(atan2(-p.z, p.x) / TAU, p.y / (TAU * radius)) * count;
}

/// The position on a flat pattern for point `p`, when the pattern is wrapped round an egg that
/// stands on the y axis. `radius` is the egg's width from its middle, and `half_height` its
/// height from its middle. The pattern repeats `repeats` times on the way round, at every
/// height. It gets smaller towards the tips and keeps its proportions. It also covers a flat
/// end, so cut a flat end afterwards. Near the tips, the pattern soon becomes too small for the
/// grid, so reduce its depth there, as in the example.
///
/// ```
/// // Scales that get smaller towards the top and the bottom.
/// let narrower = min(length(p.xz) / 0.6, 1.0);
/// return d - 0.04 * narrower * scales(around_egg(p, 20.0, 0.6, 0.8));
/// ```
fn around_egg(p: vec3<f32>, repeats: f32, radius: f32, half_height: f32) -> vec2<f32> {
    let count = max(round(repeats), 1.0);
    let taller = half_height / radius;
    // How steeply the egg faces upwards in the direction of `p`, as a tangent and as a sine.
    let rise = p.y / (taller * taller * max(length(p.xz), 1e-6 * radius));
    let up = rise / sqrt(1.0 + rise * rise);
    // The height of this point on a map that keeps shapes as they are, like the Mercator map of
    // the Earth. `asinh` is taken of the positive value and the sign is put back afterwards,
    // because far below 0 a GPU may work out `asinh` as the logarithm of 0.
    var chart = sign(rise) * asinh(abs(rise));
    if taller > 1.0 {
        let longer = sqrt(taller * taller - 1.0);
        chart += longer * atan(longer * up);
    } else {
        let flatter = sqrt(1.0 - taller * taller);
        chart -= flatter * atanh(flatter * up);
    }
    return vec2<f32>(atan2(-p.z, p.x), chart) / TAU * count;
}

/// How much of a flat pattern to use from each of three sides, for a surface with the given
/// `normal`. The three parts add up to 1. `x` is for the pattern at `p.zy`, `y` for `p.xz` and
/// `z` for `p.xy`. The sides blend into each other where the surface turns.
///
/// ```
/// // Tiles on whichever side of the model, blended where it turns.
/// let sides = facing(surface_normal(p));
/// let q = p / 0.2;
/// let across_x = sides.x * hexagons(q.zy, 0.1);
/// let across_y = sides.y * hexagons(q.xz, 0.1);
/// let across_z = sides.z * hexagons(q.xy, 0.1);
/// return d - 0.02 * (across_x + across_y + across_z);
/// ```
fn facing(normal: vec3<f32>) -> vec3<f32> {
    let squared = normal * normal;
    let weights = squared * squared;
    return weights / max(weights.x + weights.y + weights.z, 1e-6);
}
