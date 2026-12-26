// Ways to move space: each takes the point `p` and gives the point to evaluate a field at,
// so the field shows turned, placed, mirrored, repeated, twisted or bent.
//
// On a shape, evaluate the shape at the moved point: `box(rotate(p, axis, 0.5), size)`. On
// the model itself, read the input field there with `distill::script::sample_sdf`:
//
//     return sample_sdf(twist(p, 2.0));
//
// Turning, placing and mirroring keep a true distance. Twisting and bending stretch the field, more
// as their rate and the model's size grow, so steps after them that rely on true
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

/// The point a shape or a flat pattern is evaluated at to show placed at `center`, facing along
/// `normal`, of any length but 0: x and y lie across it, as seen from in front, and z is how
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
    let front = normalize(normal);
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
/// `center`, its y axis pointing along `direction`, of any length but 0, and turned `turn`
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
/// normal) > offset`, mirrored onto the side behind.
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

/// The point a field is evaluated at to show it bent in the xy plane: each slice across x
/// turned about the z axis by `rate * x` radians, right-handed, so a bar along x curls up for a
/// positive rate and down for a negative one.
///
/// ```
/// // Bend the model, its ends curling up.
/// return sample_sdf(bend(p, 0.5));
/// ```
fn bend(p: vec3<f32>, rate: f32) -> vec3<f32> {
    return rotate(p, vec3<f32>(0.0, 0.0, 1.0), rate * p.x);
}
