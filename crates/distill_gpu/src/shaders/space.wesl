// Ways to move space: each takes the point `p` and gives the point to evaluate a field at,
// so the field shows turned, placed, mirrored, repeated, twisted, bent or laid along a curve.
//
// On a shape, evaluate the shape at the moved point: `box(rotate(p, axis, 0.5), size)`. On
// the model itself, read the input field there with `distill::script::sample_sdf`:
//
//     return sample_sdf(twist(p, 2.0));
//
// Turning, placing and mirroring keep a true distance, but for a solid cut off at the mirror's
// plane or just past it, whose distances are to that cut. Twisting and bending stretch the field,
// more as their rate and the model's size grow, so steps after them that rely on true
// distances, such as `shell`, come out uneven; put those first. Read past the grid's
// edge, the input field holds the edge's value. The grid leaves room for a model turned
// or moved past its mesh's bounds, as a rough look at the result finds it.

/// The point a shape is evaluated at to show turned by `angle` radians about `axis`, a unit
/// vector through the origin, right-handed: counterclockwise with the axis pointing at you. A
/// quarter turn, 1.5708, takes what points along +y to +z about x, +z to +x about y, and +x to
/// +y about z. Turn about a centre `c` with `rotate(p - c, axis, angle)`.
///
/// ```
/// // A cone turned from pointing up, along +y, to point along +z.
/// let q = rotate(p, vec3<f32>(1.0, 0.0, 0.0), 1.5708);
/// return op_union(d, cone(q, 0.5, 0.2, 0.0));
/// ```
fn rotate(p: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    // Turning the point back by `angle` shows the field turned forward.
    let c = cos(angle);
    let s = sin(angle);
    return p * c - cross(axis, p) * s + axis * dot(axis, p) * (1.0 - c);
}

/// Which way `direction` points, as a vector 1 long. One of no length points nowhere, and is
/// taken as up, +y.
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

/// The point a shape or a flat pattern is evaluated at to show placed at `center`, facing along
/// `normal`, of any length: x and y lie across it, as seen from in front, and z is how
/// far in front of it `p` is. Its y points as near to +y as it can, or to -z when it faces
/// straight up or down, then `turn` radians counterclockwise from there. A flat pattern lies
/// across it at this point's `xy`.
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

/// The point a shape around the y axis, such as `cylinder`, is evaluated at to show placed at
/// `center`, its y axis pointing along `direction`, of any length, and turned `turn`
/// radians about it, counterclockwise with it pointing at you. Pointing straight up with no
/// turn, it is only moved.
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

/// The point a field is evaluated at to show its side in front of a plane, where `dot(p,
/// normal) > offset`, mirrored onto the side behind. A half made to be mirrored should run on
/// past the plane, or a seam is left there.
///
/// ```
/// // Make the model symmetric across x = 0, copying its +x half.
/// return sample_sdf(mirror(p, vec3<f32>(1.0, 0.0, 0.0), 0.0));
/// ```
fn mirror(p: vec3<f32>, normal: vec3<f32>, offset: f32) -> vec3<f32> {
    let behind = dot(p, normal) - offset;
    return p - 2.0 * min(behind, 0.0) * normal;
}

/// The point a shape centred on the origin is evaluated at to show copies of it every `spacing`
/// along each axis, `count` copies either side of the first: a row of holes, a grid of studs. A
/// count of 0 on an axis leaves no copies along it. The distance is exact only while each copy
/// fits within its `spacing`.
///
/// ```
/// // Nine holes in a row along x, 0.2 apart.
/// let q = repeat(p, vec3<f32>(0.2, 1.0, 1.0), vec3<f32>(4.0, 0.0, 0.0));
/// return op_difference(d, cylinder(q, 0.05, 10.0));
/// ```
fn repeat(p: vec3<f32>, spacing: vec3<f32>, count: vec3<f32>) -> vec3<f32> {
    return p - spacing * clamp(round(p / spacing), -count, count);
}

/// The point a shape is evaluated at to show copies of it round the y axis, one every `spacing`
/// radians, with `count` copies either side of the first: bolt holes, petals, the spokes of a
/// wheel. Put the shape where the first copy goes, on the +x side; the others are turned with
/// it. For a full ring of n, use a spacing of `6.28318 / n` and a count of n.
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

/// The point a shape made along the x axis is evaluated at to show it along a curve from `a` to
/// `c`, pulled towards `b` on the way: a handle, a rail, a tail. x is how far along the curve,
/// from its middle, so it goes half of `curve_length(a, b, c)` either way, and straight on past
/// the ends; y points to the inside of the bend and z square to it. Give it to `repeat` to space
/// things evenly along the curve. What is further to the inside than the bend is tight is lost.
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
    // The nearest of some points along it, then where between that one's neighbours the curve
    // goes square to the way to `p`.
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
    // Which way it goes, or from end to end where it stops, as at an end that `b` is at.
    var way = out + t * bend;
    if dot(way, way) <= 1e-8 * (dot(out, out) + dot(bend, bend)) {
        way = c - a;
    }
    let forward = normalize(way);
    // Square to the plane the curve is in, or any way square to it if it is straight.
    var up = cross(out, bend);
    if dot(up, up) <= 1e-10 * dot(out, out) * dot(out, out) {
        let level = abs(forward.z) > 0.9;
        up = cross(forward, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 1.0, 0.0), level));
    }
    up = normalize(up);
    // `off` has some of `forward` only past the ends.
    let along = length_to(out, bend, t) - 0.5 * length_to(out, bend, 1.0) + dot(off, forward);
    return vec3<f32>(along, dot(off, cross(up, forward)), dot(off, up));
}

/// How long the curve of `along_curve` is, from `a` to `c`: divide it by how many things to
/// space along it.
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

// How long the curve `t * (2 * out + t * bend)` is up to `t`, as the sum of its speed at places
// along it, weighed as Gauss and Legendre do. The exact sum loses its figures where a curve is
// nearly straight.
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

/// The point a field is evaluated at to show it twisted about the y axis: each slice across y
/// turned by `rate * y` radians, right-handed.
///
/// ```
/// // Twist the model.
/// return sample_sdf(twist(p, 2.0));
/// ```
fn twist(p: vec3<f32>, rate: f32) -> vec3<f32> {
    return rotate(p, vec3<f32>(0.0, 1.0, 0.0), rate * p.y);
}

/// The point a field is evaluated at to show it bent in the xy plane, into an arc about the z
/// axis: what lies along the x axis keeps its length and turns by `rate` radians for each model
/// unit of it, its ends curling up, towards +y, or down for a negative rate. The arc's radius is
/// `1 / rate`: what is further than that from the x axis on the inside of the bend is lost.
///
/// ```
/// // Bend the model, its ends curling up.
/// return sample_sdf(bend(p, 0.5));
/// ```
fn bend(p: vec3<f32>, rate: f32) -> vec3<f32> {
    if rate == 0.0 {
        return p;
    }
    // How far `p` is from the arc's middle, as parts of its radius, `1 / rate`.
    let away = vec2<f32>(rate * p.x, 1.0 - rate * p.y);
    // The radius less that distance, written so as not to take one large number from another
    // where the bend is slight.
    let up = (2.0 * p.y - rate * dot(p.xy, p.xy)) / (1.0 + length(away));
    return vec3<f32>(atan2(away.x, away.y) / rate, up, p.z);
}
