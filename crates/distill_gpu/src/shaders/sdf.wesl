// Shapes, ways to combine fields, and ways to hollow and cut them. Shapes are centred on
// the origin; move them by passing `p - center`. Formulas from Inigo Quilez.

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

/// A box reaching `half_size` from its centre along each axis.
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

/// A torus around the y axis: `radii.x` to the tube's centre, `radii.y` the tube's radius.
///
/// ```
/// // A ring round the middle.
/// return op_union(d, torus(p, vec2<f32>(0.8, 0.1)));
/// ```
fn torus(p: vec3<f32>, radii: vec2<f32>) -> f32 {
    let q = vec2<f32>(length(p.xz) - radii.x, p.y);
    return length(q) - radii.y;
}

/// A box like `box`, its edges and corners rounded over `radius`, which is at most its smallest
/// half size.
///
/// ```
/// // A block with soft edges.
/// return op_union(d, round_box(p, vec3<f32>(0.6, 0.2, 0.4), 0.05));
/// ```
fn round_box(p: vec3<f32>, half_size: vec3<f32>, radius: f32) -> f32 {
    return box(p, half_size - vec3<f32>(radius)) - radius;
}

/// A cylinder around the y axis, `radius` wide, reaching `half_height` up and down, its ends
/// flat. Lay it along another axis with `distill::space::rotate`.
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

/// A capsule: every point within `radius` of the segment from `a` to `b`. A rod, a limb, a
/// handle.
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

/// A cone around the y axis with its tip cut off: `bottom` wide at `-half_height`, `top` wide
/// at `half_height`. A `top` of 0 gives a pointed cone.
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

/// A prism around the y axis, reaching `half_height` up and down, its ends flat: `sides`, a
/// whole number from 3, all alike, with corners `radius` from the axis. One side faces +z. With
/// 6 sides it is `1.732 * radius` from side to side.
///
/// ```
/// // A hole for a hexagonal nut.
/// return op_difference(d, prism(p, 0.2, 0.1, 6.0));
/// ```
fn prism(p: vec3<f32>, radius: f32, half_height: f32, sides: f32) -> f32 {
    let half_turn = 3.14159265 / max(round(sides), 3.0);
    // Turned to the side facing +z. On the axis, where there is no angle, any will do.
    let on_axis = all(p.xz == vec2<f32>(0.0));
    let angle = select(atan2(p.x, p.z), 0.0, on_axis);
    let from_middle = angle - 2.0 * half_turn * round(angle / (2.0 * half_turn));
    // Across the side, from its middle, and out from it.
    let q = length(p.xz) * vec2<f32>(abs(sin(from_middle)), cos(from_middle));
    let past = q - radius * vec2<f32>(sin(half_turn), cos(half_turn));
    let outline = length(vec2<f32>(max(past.x, 0.0), past.y)) * sign(past.y);
    return raised(outline, p.y, half_height);
}

/// A wedge, or ramp: the lower half of a `box` of `half_size`, cut from its top edge at the
/// back, -z, down to its bottom edge at the front, +z.
///
/// ```
/// // A ramp up to the back.
/// return op_union(d, wedge(p, vec3<f32>(0.3, 0.2, 0.5)));
/// ```
fn wedge(p: vec3<f32>, half_size: vec3<f32>) -> f32 {
    let h = half_size.zy;
    let q = p.zy;
    // The nearest point on each side of the triangle, from the side to `q`.
    let bottom = q - vec2<f32>(clamp(q.x, -h.x, h.x), -h.y);
    let back = q - vec2<f32>(-h.x, clamp(q.y, -h.y, h.y));
    let down = vec2<f32>(h.x, -h.y);
    let slope = q - down * clamp(dot(q, down) / max(dot(down, down), 1e-20), -1.0, 1.0);
    let nearest = sqrt(min(dot(slope, slope), min(dot(bottom, bottom), dot(back, back))));
    let inside = q.x > -h.x && q.y > -h.y && dot(q, h.yx) < 0.0;
    return raised(select(nearest, -nearest, inside), p.x, half_size.x);
}

/// A tube around the y axis, open at both ends: `radius` to its outside, with a wall
/// `thickness` thick inside that, reaching `half_height` up and down. A ring, a bushing, a
/// collar.
///
/// ```
/// // A collar round the model.
/// return op_union(d, tube(p, 0.5, 0.1, 0.2));
/// ```
fn tube(p: vec3<f32>, radius: f32, thickness: f32, half_height: f32) -> f32 {
    let half_wall = 0.5 * thickness;
    return raised(abs(length(p.xz) - radius + half_wall) - half_wall, p.y, half_height);
}

/// A flat shape given a thickness, with flat ends: `outline` is the distance to the flat shape,
/// negative inside it, and `along` how far `p` is from the middle, along the way it is raised.
/// For the outline, use `polygon`, or join and cut flat shapes as you would solid ones: a disc
/// is `length(p.xz) - radius`.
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

/// The distance to a flat shape with straight sides, negative inside: the first `count` of
/// `corners`, 3 to 16 of them, in order round it either way, joined up. Its sides may turn in,
/// as a star's do, but not cross. Subtract a radius to round its corners, and give it to
/// `raised` for a solid.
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
    // What is given to a function can only be read at places known beforehand.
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
        // Inside, a line out along x crosses an odd number of sides.
        if (start.y > q.y) != (to.y > q.y) && away.x < side.x * away.y / side.y {
            inside = !inside;
        }
        start = to;
    }
    return select(1.0, -1.0, inside) * sqrt(nearest);
}

/// An ellipsoid reaching `radii` from its centre along each axis. Not an exact distance: right
/// on its surface and close near it, less so far away and the more its radii differ.
///
/// ```
/// // An egg, instead of the model.
/// return ellipsoid(p, vec3<f32>(0.4, 0.6, 0.4));
/// ```
fn ellipsoid(p: vec3<f32>, radii: vec3<f32>) -> f32 {
    let k0 = length(p / radii);
    let k1 = length(p / (radii * radii));
    // At the centre the formula is 0 / 0; the deepest a point can be is the smallest radius.
    let centre = -min(radii.x, min(radii.y, radii.z));
    return select(k0 * (k0 - 1.0) / max(k1, 1e-20), centre, k1 < 1e-12);
}

/// The half-space below a plane: negative where `dot(p, normal) < offset`, so `normal`, a unit
/// vector, points out of it.
///
/// ```
/// // Cut flat at a height of -0.5, removing what is below.
/// let below = plane(p, vec3<f32>(0.0, 1.0, 0.0), -0.5);
/// return op_difference(d, below);
/// ```
fn plane(p: vec3<f32>, normal: vec3<f32>, offset: f32) -> f32 {
    return dot(p, normal) - offset;
}

/// The shape `d` hollowed: a wall `thickness` model units thick just inside its surface, so its
/// outside stays where it was. Exact only while `d` is a true distance; a wall thinner than a
/// few voxels breaks up. Put a step that cuts the shape before the step that hollows it to give
/// the cut face a wall; cut after, and the cut is left open.
///
/// ```
/// // Hollow the model, with walls 0.1 thick.
/// return shell(d, 0.1);
/// ```
fn shell(d: f32, thickness: f32) -> f32 {
    return max(d, -d - thickness);
}

/// The model `d` and a `shape` put together as `operation` says: 0 is their union, 1 the
/// subtraction of the shape and 2 their intersection, for a step to offer as a choice. The seam
/// is rounded over about `blend` model units, or sharp at 0.
///
/// ```
/// // Cut a ball away, the seam rounded over a little.
/// return combine(d, sphere(p, 0.5), 1u, 0.05);
/// ```
fn combine(d: f32, shape: f32, operation: u32, blend: f32) -> f32 {
    // The union is the one worked out: the others are it, turned inside out.
    let a = select(-d, d, operation == 0u);
    let b = select(shape, -shape, operation == 2u);
    let sharp = op_union(a, b);
    let joined = select(sharp, op_smooth_union(a, b, max(blend, 1e-20)), blend > 0.0);
    return select(-joined, joined, operation == 0u);
}

/// Inside either.
///
/// ```
/// // Add a ball.
/// return op_union(d, sphere(p, 0.5));
/// ```
fn op_union(a: f32, b: f32) -> f32 {
    return min(a, b);
}

/// Inside both.
///
/// ```
/// // Keep only what is within a ball.
/// return op_intersection(d, sphere(p, 0.5));
/// ```
fn op_intersection(a: f32, b: f32) -> f32 {
    return max(a, b);
}

/// Inside `a` but not `b`.
///
/// ```
/// // Cut a ball away.
/// return op_difference(d, sphere(p, 0.5));
/// ```
fn op_difference(a: f32, b: f32) -> f32 {
    return max(a, -b);
}

/// Like `op_union`, with the seam rounded over about `k` model units.
///
/// ```
/// // Add a ball that runs into the model.
/// return op_smooth_union(d, sphere(p, 0.5), 0.1);
/// ```
fn op_smooth_union(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

/// Like `op_intersection`, with the seam rounded over about `k` model units.
///
/// ```
/// // Keep only what is within a ball, with no sharp edge.
/// return op_smooth_intersection(d, sphere(p, 0.5), 0.1);
/// ```
fn op_smooth_intersection(a: f32, b: f32, k: f32) -> f32 {
    return -op_smooth_union(-a, -b, k);
}

/// Like `op_difference`, with the seam rounded over about `k` model units.
///
/// ```
/// // Press a ball in, leaving a soft rim.
/// return op_smooth_difference(d, sphere(p, 0.5), 0.1);
/// ```
fn op_smooth_difference(a: f32, b: f32, k: f32) -> f32 {
    return op_smooth_intersection(a, -b, k);
}
