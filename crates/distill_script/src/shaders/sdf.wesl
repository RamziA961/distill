// Shapes, ways to combine fields, and ways to hollow and cut them. Shapes are centred on the
// origin. To move one, pass `p - center`. The formulas are from Inigo Quilez.

/// A sphere of radius `r`.
///
/// ```
/// // A ball on top of the model.
/// let ball = sphere(p - vec3<f32>(0.0, 0.8, 0.0), 0.3);
/// return op_union(d, ball);
/// ```
fn sphere(p: vec3<f32>, r: f32) -> f32 {
    return length(p) - r;
}

/// A box that reaches `half_size` from its centre along each axis.
///
/// ```
/// // A square hole right through, along z.
/// let hole = box(p, vec3<f32>(0.2, 0.2, 10.0));
/// return op_difference(d, hole);
/// ```
fn box(p: vec3<f32>, half_size: vec3<f32>) -> f32 {
    let q = abs(p) - half_size;
    return length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

/// A torus around the y axis. `radii.x` is the distance from its centre to the middle of the
/// tube, and `radii.y` is the tube's radius.
///
/// ```
/// // A ring round the middle.
/// return op_union(d, torus(p, vec2<f32>(0.8, 0.1)));
/// ```
fn torus(p: vec3<f32>, radii: vec2<f32>) -> f32 {
    let q = vec2<f32>(length(p.xz) - radii.x, p.y);
    return length(q) - radii.y;
}

/// A `box` whose edges and corners are rounded with the given `radius`, which can be at most the
/// smallest half size.
///
/// ```
/// // A block with soft edges.
/// return op_union(d, round_box(p, vec3<f32>(0.6, 0.2, 0.4), 0.05));
/// ```
fn round_box(p: vec3<f32>, half_size: vec3<f32>, radius: f32) -> f32 {
    return box(p, half_size - vec3<f32>(radius)) - radius;
}

/// A cylinder around the y axis with flat ends. `radius` is its width from the axis, and it
/// reaches `half_height` up and down. To lay it along another axis, use
/// `distill::space::rotate`.
///
/// ```
/// // A hole along z: a cylinder stands along y until it is turned.
/// let q = rotate(p, vec3<f32>(1.0, 0.0, 0.0), 1.5708);
/// return op_difference(d, cylinder(q, 0.1, 10.0));
/// ```
fn cylinder(p: vec3<f32>, radius: f32, half_height: f32) -> f32 {
    let q = abs(vec2<f32>(length(p.xz), p.y)) - vec2<f32>(radius, half_height);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0)));
}

/// A capsule: every point within `radius` of the straight line from `a` to `b`. Use it for a
/// rod, a limb or a handle.
///
/// ```
/// // A rod from one point to another.
/// let start = vec3<f32>(-0.5, 0.0, 0.0);
/// let end = vec3<f32>(0.5, 0.6, 0.0);
/// return op_union(d, capsule(p, start, end, 0.1));
/// ```
fn capsule(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, radius: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-20), 0.0, 1.0);
    return length(pa - ba * h) - radius;
}

/// A cone around the y axis with its tip cut off. Its radius is `bottom` at `-half_height`, and
/// `top` at `half_height`. With a `top` of 0, the cone is pointed.
///
/// ```
/// // A spike 0.6 tall, its base at a height of 0.8.
/// let spike = cone(p - vec3<f32>(0.0, 1.1, 0.0), 0.3, 0.2, 0.0);
/// return op_union(d, spike);
/// ```
fn cone(p: vec3<f32>, half_height: f32, bottom: f32, top: f32) -> f32 {
    let q = vec2<f32>(length(p.xz), p.y);
    let k1 = vec2<f32>(top, half_height);
    let k2 = vec2<f32>(top - bottom, 2.0 * half_height);
    let ca = vec2<f32>(q.x - min(q.x, select(top, bottom, q.y < 0.0)), abs(q.y) - half_height);
    let cb = q - k1 + k2 * clamp(dot(k1 - q, k2) / max(dot(k2, k2), 1e-20), 0.0, 1.0);
    let s = select(1.0, -1.0, cb.x < 0.0 && ca.y < 0.0);
    return s * sqrt(min(dot(ca, ca), dot(cb, cb)));
}

/// A prism around the y axis with flat ends, which reaches `half_height` up and down. It has
/// `sides` equal sides, a whole number from 3 up, and its corners are `radius` from the axis.
/// One side faces +z. With 6 sides, it measures `1.732 * radius` from side to side.
///
/// ```
/// // A hole for a hexagonal nut.
/// return op_difference(d, prism(p, 0.2, 0.1, 6.0));
/// ```
fn prism(p: vec3<f32>, radius: f32, half_height: f32, sides: f32) -> f32 {
    let half_turn = 3.14159265 / max(round(sides), 3.0);
    // Turn to the side that faces +z. A point on the axis has no angle, so any side will do.
    let on_axis = all(p.xz == vec2<f32>(0.0));
    let angle = select(atan2(p.x, p.z), 0.0, on_axis);
    let from_middle = angle - 2.0 * half_turn * round(angle / (2.0 * half_turn));
    // The position across the side, from its middle, and the distance out from the axis.
    let q = length(p.xz) * vec2<f32>(abs(sin(from_middle)), cos(from_middle));
    let past = q - radius * vec2<f32>(sin(half_turn), cos(half_turn));
    let outline = length(vec2<f32>(max(past.x, 0.0), past.y)) * sign(past.y);
    return raised(outline, p.y, half_height);
}

/// A wedge, or ramp. It is the lower half of a `box` of `half_size`, cut from the top edge at
/// the back, -z, down to the bottom edge at the front, +z.
///
/// ```
/// // A ramp up to the back.
/// return op_union(d, wedge(p, vec3<f32>(0.3, 0.2, 0.5)));
/// ```
fn wedge(p: vec3<f32>, half_size: vec3<f32>) -> f32 {
    let h = half_size.zy;
    let q = p.zy;
    // The vector to `q` from the nearest point on each side of the triangle.
    let bottom = q - vec2<f32>(clamp(q.x, -h.x, h.x), -h.y);
    let back = q - vec2<f32>(-h.x, clamp(q.y, -h.y, h.y));
    let down = vec2<f32>(h.x, -h.y);
    let slope = q - down * clamp(dot(q, down) / max(dot(down, down), 1e-20), -1.0, 1.0);
    let nearest = sqrt(min(dot(slope, slope), min(dot(bottom, bottom), dot(back, back))));
    let inside = q.x > -h.x && q.y > -h.y && dot(q, h.yx) < 0.0;
    return raised(select(nearest, -nearest, inside), p.x, half_size.x);
}

/// A tube around the y axis, open at both ends, which reaches `half_height` up and down.
/// `radius` is the distance to its outside, and the wall is `thickness` thick, inwards from
/// there. Use it for a ring, a bushing or a collar.
///
/// ```
/// // A collar round the model.
/// return op_union(d, tube(p, 0.5, 0.1, 0.2));
/// ```
fn tube(p: vec3<f32>, radius: f32, thickness: f32, half_height: f32) -> f32 {
    let half_wall = 0.5 * thickness;
    return raised(abs(length(p.xz) - radius + half_wall) - half_wall, p.y, half_height);
}

/// A flat shape made solid, with flat ends. `outline` is the distance to the flat shape,
/// negative inside it. `along` is how far `p` is from the middle, in the direction in which the
/// shape is raised. For the outline, use `polygon`, or combine flat shapes in the same way as
/// solid ones. A disc, for example, is `length(p.xz) - radius`.
///
/// ```
/// // A washer lying on the model.
/// let outline = op_difference(length(p.xz) - 0.4, length(p.xz) - 0.2);
/// return op_union(d, raised(outline, p.y - 0.75, 0.1));
/// ```
fn raised(outline: f32, along: f32, half_height: f32) -> f32 {
    let q = vec2<f32>(outline, abs(along) - half_height);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0)));
}

/// The distance to a flat shape with straight sides, negative inside. Its corners are the first
/// `count` of `corners`, from 3 to 16, in order round the shape in either direction. The shape
/// may have inward corners, as a star does, but its sides must not cross. Subtract a radius to
/// round its corners. Give it to `raised` to make a solid.
///
/// ```
/// // An arrowhead on the model, pointing along +x.
/// var corners: array<vec2<f32>, 16>;
/// corners[0] = vec2<f32>(0.5, 0.0);
/// corners[1] = vec2<f32>(-0.4, 0.3);
/// corners[2] = vec2<f32>(-0.2, 0.0);
/// corners[3] = vec2<f32>(-0.4, -0.3);
/// return op_union(d, raised(polygon(p.xz, corners, 4u), p.y - 0.75, 0.1));
/// ```
fn polygon(q: vec2<f32>, corners: array<vec2<f32>, 16>, count: u32) -> f32 {
    // WGSL can only read an array parameter at constant indices, so copy it to a variable.
    var corner = corners;
    let sides = clamp(count, 1u, 16u);
    var nearest = 1e30;
    var inside = false;
    var start = corner[sides - 1u];
    for (var i = 0u; i < sides; i++) {
        let to = corner[i];
        let side = to - start;
        let away = q - start;
        let part = clamp(dot(away, side) / max(dot(side, side), 1e-20), 0.0, 1.0);
        let off = away - part * side;
        nearest = min(nearest, dot(off, off));
        // A point is inside if a line from it along x crosses an odd number of sides.
        if (start.y > q.y) != (to.y > q.y) && away.x < side.x * away.y / side.y {
            inside = !inside;
        }
        start = to;
    }
    return select(1.0, -1.0, inside) * sqrt(nearest);
}

/// An ellipsoid that reaches `radii` from its centre along each axis. The distance is not exact.
/// It is right on the surface and close to right near it, but becomes less accurate further
/// away, and as the radii differ more.
///
/// ```
/// // An egg, instead of the model.
/// return ellipsoid(p, vec3<f32>(0.4, 0.6, 0.4));
/// ```
fn ellipsoid(p: vec3<f32>, radii: vec3<f32>) -> f32 {
    let k0 = length(p / radii);
    let k1 = length(p / (radii * radii));
    // At the centre, the formula gives 0 / 0. The depth there is the smallest radius.
    let centre = -min(radii.x, min(radii.y, radii.z));
    return select(k0 * (k0 - 1.0) / max(k1, 1e-20), centre, k1 < 1e-12);
}

/// Everything below a plane: negative where `dot(p, normal) < offset`. `normal` must be a unit
/// vector, and points out of the solid side.
///
/// ```
/// // Cut flat at a height of -0.5, removing what is below.
/// let below = plane(p, vec3<f32>(0.0, 1.0, 0.0), -0.5);
/// return op_difference(d, below);
/// ```
fn plane(p: vec3<f32>, normal: vec3<f32>, offset: f32) -> f32 {
    return dot(p, normal) - offset;
}

/// Hollows the shape `d`, leaving a wall `thickness` model units thick just inside its surface.
/// The outside stays where it was. This is only exact while `d` is a true distance, and a wall
/// thinner than a few voxels breaks up. If the shape is cut in a step before this one, the cut
/// face gets a wall. If it is cut afterwards, the cut is left open.
///
/// ```
/// // Hollow the model, with walls 0.1 thick.
/// return shell(d, 0.1);
/// ```
fn shell(d: f32, thickness: f32) -> f32 {
    return max(d, -d - thickness);
}

/// Combines the model `d` with a `shape`. `operation` is 0 for their union, 1 to subtract the
/// shape, and 2 for their intersection, so a step can offer it as a choice. The seam is rounded
/// over about `blend` model units, and is sharp at 0.
///
/// ```
/// // Cut a ball away, the seam rounded over a little.
/// return combine(d, sphere(p, 0.5), 1u, 0.05);
/// ```
fn combine(d: f32, shape: f32, operation: u32, blend: f32) -> f32 {
    // Only the union is worked out. The other two are the same thing turned inside out.
    let a = select(-d, d, operation == 0u);
    let b = select(shape, -shape, operation == 2u);
    let sharp = op_union(a, b);
    let joined = select(sharp, op_smooth_union(a, b, max(blend, 1e-20)), blend > 0.0);
    return select(-joined, joined, operation == 0u);
}

/// Everything inside `a`, `b` or both.
///
/// ```
/// // Add a ball.
/// return op_union(d, sphere(p, 0.5));
/// ```
fn op_union(a: f32, b: f32) -> f32 {
    return min(a, b);
}

/// Everything inside both `a` and `b`.
///
/// ```
/// // Keep only what is within a ball.
/// return op_intersection(d, sphere(p, 0.5));
/// ```
fn op_intersection(a: f32, b: f32) -> f32 {
    return max(a, b);
}

/// Everything inside `a` but not inside `b`.
///
/// ```
/// // Cut a ball away.
/// return op_difference(d, sphere(p, 0.5));
/// ```
fn op_difference(a: f32, b: f32) -> f32 {
    return max(a, -b);
}

/// The same as `op_union`, but with the seam rounded over about `k` model units.
///
/// ```
/// // Add a ball that runs into the model.
/// return op_smooth_union(d, sphere(p, 0.5), 0.1);
/// ```
fn op_smooth_union(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

/// The same as `op_intersection`, but with the seam rounded over about `k` model units.
///
/// ```
/// // Keep only what is within a ball, with no sharp edge.
/// return op_smooth_intersection(d, sphere(p, 0.5), 0.1);
/// ```
fn op_smooth_intersection(a: f32, b: f32, k: f32) -> f32 {
    return -op_smooth_union(-a, -b, k);
}

/// The same as `op_difference`, but with the seam rounded over about `k` model units.
///
/// ```
/// // Press a ball in, leaving a soft rim.
/// return op_smooth_difference(d, sphere(p, 0.5), 0.1);
/// ```
fn op_smooth_difference(a: f32, b: f32, k: f32) -> f32 {
    return op_smooth_intersection(a, -b, k);
}

/// The same as `op_union`, but with a round fillet of radius `r` in the corner where `a` and `b`
/// meet, as a machinist would cut it. Use it for parts that have to fit, and `op_smooth_union` for
/// shapes that should look grown together.
///
/// The fillet is a true quarter of a circle where the two surfaces meet at right angles, and both
/// `a` and `b` are true distances. So is the result then. At other angles it is part of an ellipse:
/// flatter in a wide corner, and tighter in a narrow one.
///
/// Flat sides of `a` and `b` that lie in one plane, or nearly, bulge as they do with
/// `op_smooth_union`. Make the parts longer there, and cut them to size together afterwards.
///
/// ```
/// // A post on a plate, with a fillet around its foot.
/// let plate = cylinder(p + vec3<f32>(0.0, 0.6, 0.0), 0.8, 0.2);
/// let post = cylinder(p, 0.25, 0.5);
/// return op_round_union(plate, post, 0.15);
/// ```
fn op_round_union(a: f32, b: f32, r: f32) -> f32 {
    // Both distances are `r` in the middle of the circle.
    let to_middle = max(vec2<f32>(r - a, r - b), vec2<f32>(0.0));
    return max(r, min(a, b)) - length(to_middle);
}

/// The same as `op_intersection`, but the edge where the surfaces of `a` and `b` meet is rounded
/// with the radius `r`. What `op_round_union` says about angles and distances is true here too.
///
/// ```
/// // A disc with round edges.
/// let side = length(p.xz) - 0.6;
/// let ends = abs(p.y) - 0.3;
/// return op_round_intersection(side, ends, 0.1);
/// ```
fn op_round_intersection(a: f32, b: f32, r: f32) -> f32 {
    return -op_round_union(-a, -b, r);
}

/// The same as `op_difference`, but the edge of the cut is rounded with the radius `r`. What
/// `op_round_union` says about angles and distances is true here too.
///
/// ```
/// // A hole from top to bottom, with round rims.
/// return op_round_difference(d, length(p.xz) - 0.2, 0.05);
/// ```
fn op_round_difference(a: f32, b: f32, r: f32) -> f32 {
    return op_round_intersection(a, -b, r);
}
