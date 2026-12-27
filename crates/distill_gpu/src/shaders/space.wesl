// Ways to transform space. Each function takes the point `p`, and returns the point at which to
// evaluate a field instead. The field then appears turned, placed, mirrored, repeated, twisted,
// bent or laid along a curve.
//
// To transform a shape, evaluate it at the returned point: `box(rotate(p, axis, 0.5), size)`. To
// transform the model itself, read the input field at that point with
// `distill::script::sample_sdf`:
//
//     return sample_sdf(twist(p, 2.0));
//
// Turning, placing and mirroring keep the field a true distance. The exception is a solid that
// ends at the mirror's plane or just past it, whose distances are then to that end. Twisting and
// bending stretch the field, more so with a higher rate and a larger model. Later steps that
// rely on true distances, such as `shell`, then give uneven results, so put those first.
//
// Outside the grid, the input field has the value at the grid's edge. If a model is turned or
// moved past its mesh's bounds, the grid makes room for it, because a rough look at the result
// shows how far it reaches.

/// Turns a shape by `angle` radians around `axis`, a unit vector through the origin. The turn is
/// counterclockwise when the axis points at you. A quarter turn, 1.5708, moves +y to +z when
/// turning around x, +z to +x around y, and +x to +y around z. To turn around a centre `c`, use
/// `rotate(p - c, axis, angle)`.
///
/// ```
/// // A cone turned from pointing up, along +y, to point along +z.
/// let q = rotate(p, vec3<f32>(1.0, 0.0, 0.0), 1.5708);
/// return op_union(d, cone(q, 0.5, 0.2, 0.0));
/// ```
fn rotate(p: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    // Turning the point back by `angle` makes the field appear turned forward.
    let c = cos(angle);
    let s = sin(angle);
    return p * c - cross(axis, p) * s + axis * dot(axis, p) * (1.0 - c);
}

/// The direction of `direction`, as a vector of length 1. A vector of length zero has no
/// direction, and is taken to mean up, +y.
///
/// ```
/// // Cut off what is above a slanted plane through the middle.
/// let normal = unit(vec3<f32>(0.5, 1.0, 0.0));
/// return op_intersection(d, plane(p, normal, 0.0));
/// ```
fn unit(direction: vec3<f32>) -> vec3<f32> {
    let nowhere = all(direction == vec3<f32>(0.0));
    return normalize(select(direction, vec3<f32>(0.0, 1.0, 0.0), nowhere));
}

/// Places a shape or a flat pattern at `center`, facing along `normal`, which can have any
/// length. In the returned point, x and y lie across the face, as seen from in front, and z is
/// how far in front of it `p` is. y points as close to +y as possible, or to -z if the face
/// points straight up or down. It is then turned counterclockwise by `turn` radians. For a flat
/// pattern, use the returned point's `xy`.
///
/// ```
/// // A slot 0.1 deep in the side that faces +x, 0.5 from the middle.
/// let q = onto(p, vec3<f32>(0.5, 0.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), 0.0);
/// return op_difference(d, box(q, vec3<f32>(0.3, 0.05, 0.1)));
/// ```
fn onto(p: vec3<f32>, center: vec3<f32>, normal: vec3<f32>, turn: f32) -> vec3<f32> {
    let front = unit(normal);
    let level = abs(front.y) > 0.999;
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, -1.0), level);
    let right = normalize(cross(up, front));
    let away = p - center;
    let across = vec2<f32>(dot(away, right), dot(away, cross(front, right)));
    let c = cos(turn);
    let s = sin(turn);
    return vec3<f32>(
        c * across.x + s * across.y,
        c * across.y - s * across.x,
        dot(away, front),
    );
}

/// Places a shape that stands along the y axis, such as `cylinder`, at `center`, with its y axis
/// pointing along `direction`, which can have any length. The shape is also turned by `turn`
/// radians around that direction, counterclockwise when it points at you. If it points straight
/// up and is not turned, the shape is only moved.
///
/// ```
/// // A cone in the side, its tip pointing along +x.
/// let center = vec3<f32>(0.5, 0.0, 0.0);
/// let q = upright(p, center, vec3<f32>(1.0, 0.0, 0.0), 0.0);
/// return op_union(d, cone(q, 0.5, 0.2, 0.0));
/// ```
fn upright(p: vec3<f32>, center: vec3<f32>, direction: vec3<f32>, turn: f32) -> vec3<f32> {
    let q = onto(p, center, direction, turn);
    return vec3<f32>(q.x, q.z, -q.y);
}

/// Mirrors a field in a plane. The side in front of the plane, where `dot(p, normal) > offset`,
/// is copied onto the side behind it. If only half of something was made, let it continue a
/// little past the plane, or a seam is left there.
///
/// ```
/// // Make the model symmetric across x = 0, copying its +x half.
/// return sample_sdf(mirror(p, vec3<f32>(1.0, 0.0, 0.0), 0.0));
/// ```
fn mirror(p: vec3<f32>, normal: vec3<f32>, offset: f32) -> vec3<f32> {
    let behind = dot(p, normal) - offset;
    return p - 2.0 * min(behind, 0.0) * normal;
}

/// Repeats a shape that is centred on the origin, for a row of holes or a grid of studs. There
/// is a copy every `spacing` along each axis, with `count` copies on each side of the first.
/// With a count of 0, there are no copies along that axis. The distance is only exact if each
/// copy fits within its `spacing`.
///
/// ```
/// // Nine holes in a row along x, 0.2 apart.
/// let q = repeat(p, vec3<f32>(0.2, 1.0, 1.0), vec3<f32>(4.0, 0.0, 0.0));
/// return op_difference(d, cylinder(q, 0.05, 10.0));
/// ```
fn repeat(p: vec3<f32>, spacing: vec3<f32>, count: vec3<f32>) -> vec3<f32> {
    return p - spacing * clamp(round(p / spacing), -count, count);
}

/// Repeats a shape round the y axis, for bolt holes, petals or the spokes of a wheel. There is a
/// copy every `spacing` radians, with `count` copies on each side of the first. Place the shape
/// where the first copy goes, on the +x side. The other copies are turned to match. For a full
/// ring of n copies, use a spacing of `6.28318 / n` and a count of n.
///
/// ```
/// // Seven holes through a half ring, 0.35 from the middle.
/// let q = repeat_around(p, 0.45, 3.0);
/// return op_difference(d, cylinder(q - vec3<f32>(0.35, 0.0, 0.0), 0.05, 10.0));
/// ```
fn repeat_around(p: vec3<f32>, spacing: f32, count: f32) -> vec3<f32> {
    let copy = clamp(round(atan2(-p.z, p.x) / spacing), -count, count);
    return rotate(p, vec3<f32>(0.0, 1.0, 0.0), copy * spacing);
}

/// Lays a shape that was made along the x axis along a curve, for a handle, a rail or a tail.
/// The curve goes from `a` to `c`, and is pulled towards `b` on the way.
///
/// In the returned point, x is the distance along the curve from its middle, so the curve
/// reaches half of `curve_length(a, b, c)` in each direction. It continues straight past its
/// ends. y points to the inside of the bend, and z is perpendicular to it. To space things
/// evenly along the curve, pass the point to `repeat`. Anything that reaches further inwards
/// than the radius of the bend is lost.
///
/// ```
/// // A row of beads along an arch over the model.
/// let a = vec3<f32>(-0.7, 0.6, 0.0);
/// let b = vec3<f32>(0.0, 1.1, 0.0);
/// let c = vec3<f32>(0.7, 0.6, 0.0);
/// let spacing = curve_length(a, b, c) / 7.0;
/// let q = repeat(along_curve(p, a, b, c), vec3<f32>(spacing), vec3<f32>(3.0, 0.0, 0.0));
/// return op_union(d, sphere(q, 0.1));
/// ```
fn along_curve(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    // The curve is `a + t * (2 * out + t * bend)`, for `t` from 0 to 1.
    let out = b - a;
    let bend = a - 2.0 * b + c;
    // Find the nearest of several points along the curve. Then find the place between that
    // point's neighbours where the curve is perpendicular to the direction to `p`.
    const STEPS = 16;
    var t = 0.0;
    var nearest = 1e30;
    for (var i = 0; i <= STEPS; i++) {
        let at = f32(i) / f32(STEPS);
        let off = a + at * (2.0 * out + at * bend) - p;
        if dot(off, off) < nearest {
            nearest = dot(off, off);
            t = at;
        }
    }
    var low = max(t - 1.0 / f32(STEPS), 0.0);
    var high = min(t + 1.0 / f32(STEPS), 1.0);
    for (var i = 0; i < 16; i++) {
        t = 0.5 * (low + high);
        let off = a + t * (2.0 * out + t * bend) - p;
        if dot(off, out + t * bend) < 0.0 {
            low = t;
        } else {
            high = t;
        }
    }
    let off = p - (a + t * (2.0 * out + t * bend));
    // The direction of the curve here. If the curve stands still, as at an end where `b` is, use
    // the direction from end to end.
    var way = out + t * bend;
    if dot(way, way) <= 1e-8 * (dot(out, out) + dot(bend, bend)) {
        way = c - a;
    }
    let forward = normalize(way);
    // Perpendicular to the plane that the curve lies in. If the curve is straight, any direction
    // perpendicular to it will do.
    var up = cross(out, bend);
    if dot(up, up) <= 1e-10 * dot(out, out) * dot(out, out) {
        let level = abs(forward.z) > 0.9;
        up = cross(forward, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 1.0, 0.0), level));
    }
    up = normalize(up);
    // `off` only has a part along `forward` past the ends of the curve.
    let along = length_to(out, bend, t) - 0.5 * length_to(out, bend, 1.0) + dot(off, forward);
    return vec3<f32>(along, dot(off, cross(up, forward)), dot(off, up));
}

/// The length of the curve that `along_curve` uses, from `a` to `c`. To space things evenly
/// along the curve, divide this by the number of things.
///
/// ```
/// // A tube along a curve, as far as it goes.
/// let a = vec3<f32>(0.0, 0.6, 0.0);
/// let b = vec3<f32>(0.0, 1.0, 0.0);
/// let c = vec3<f32>(0.5, 0.9, 0.0);
/// let half = vec3<f32>(0.5 * curve_length(a, b, c), 0.0, 0.0);
/// return op_union(d, capsule(along_curve(p, a, b, c), -half, half, 0.08));
/// ```
fn curve_length(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> f32 {
    return length_to(b - a, a - 2.0 * b + c, 1.0);
}

// The length of the curve `t * (2 * out + t * bend)` up to `t`. It is the weighted sum of the
// curve's speed at several places along it (Gauss-Legendre quadrature). The exact formula loses
// its precision if the curve is nearly straight.
fn length_to(out: vec3<f32>, bend: vec3<f32>, t: f32) -> f32 {
    const PARTS = 4;
    let half = 0.5 * t / f32(PARTS);
    var sum = 0.0;
    for (var i = 0; i < PARTS; i++) {
        let middle = f32(2 * i + 1) * half;
        sum += 0.8888889 * length(out + middle * bend);
        sum += 0.5555556 * length(out + (middle - 0.7745967 * half) * bend);
        sum += 0.5555556 * length(out + (middle + 0.7745967 * half) * bend);
    }
    return 2.0 * half * sum;
}

/// Twists a field around the y axis. Each horizontal slice is turned by `rate * y` radians,
/// counterclockwise seen from above.
///
/// ```
/// // Twist the model.
/// return sample_sdf(twist(p, 2.0));
/// ```
fn twist(p: vec3<f32>, rate: f32) -> vec3<f32> {
    return rotate(p, vec3<f32>(0.0, 1.0, 0.0), rate * p.y);
}

/// Bends a field in the xy plane, into an arc around the z axis. Anything on the x axis keeps
/// its length, and turns by `rate` radians for each model unit along it. The ends curl up,
/// towards +y, or down if the rate is negative. The arc has a radius of `1 / rate`. Anything
/// further than that from the x axis, on the inside of the bend, is lost.
///
/// ```
/// // Bend the model, its ends curling up.
/// return sample_sdf(bend(p, 0.5));
/// ```
fn bend(p: vec3<f32>, rate: f32) -> vec3<f32> {
    if rate == 0.0 {
        return p;
    }
    // The vector from `p` to the middle of the arc, as a multiple of the arc's radius, `1 /
    // rate`.
    let away = vec2<f32>(rate * p.x, 1.0 - rate * p.y);
    // The radius minus that distance. It is written so that it does not subtract two large
    // numbers when the bend is slight.
    let up = (2.0 * p.y - rate * dot(p.xy, p.xy)) / (1.0 + length(away));
    return vec3<f32>(atan2(away.x, away.y) / rate, up, p.z);
}
