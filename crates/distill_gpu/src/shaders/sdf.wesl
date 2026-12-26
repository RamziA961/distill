// Shapes, ways to combine fields, and ways to hollow and cut them. Shapes are centred on
// the origin; move them by passing `p - center`. Formulas from Inigo Quilez.

/// A sphere of radius `r`.
fn sphere(p: vec3<f32>, r: f32) -> f32 {
    return length(p) - r;
}

/// A box reaching `half_size` from its centre along each axis.
fn box(p: vec3<f32>, half_size: vec3<f32>) -> f32 {
    let q = abs(p) - half_size;
    return length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

/// A torus around the y axis: `radii.x` to the tube's centre, `radii.y` the tube's radius.
fn torus(p: vec3<f32>, radii: vec2<f32>) -> f32 {
    let q = vec2<f32>(length(p.xz) - radii.x, p.y);
    return length(q) - radii.y;
}

/// A box like `box`, its edges and corners rounded over `radius`, which is at most its
/// smallest half size.
fn round_box(p: vec3<f32>, half_size: vec3<f32>, radius: f32) -> f32 {
    return box(p, half_size - vec3<f32>(radius)) - radius;
}

/// A cylinder around the y axis, `radius` wide, reaching `half_height` up and down, its
/// ends flat. Lay it along another axis with `distill::space::rotate`.
fn cylinder(p: vec3<f32>, radius: f32, half_height: f32) -> f32 {
    let q = abs(vec2<f32>(length(p.xz), p.y)) - vec2<f32>(radius, half_height);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0)));
}

/// A capsule: every point within `radius` of the segment from `a` to `b`. A rod, a limb, a
/// handle: `capsule(p, start, end, 0.1)`.
fn capsule(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, radius: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h) - radius;
}

/// A cone around the y axis with its tip cut off: `bottom` wide at `-half_height`, `top`
/// wide at `half_height`. A `top` of 0 gives a pointed cone.
fn cone(p: vec3<f32>, half_height: f32, bottom: f32, top: f32) -> f32 {
    let q = vec2<f32>(length(p.xz), p.y);
    let k1 = vec2<f32>(top, half_height);
    let k2 = vec2<f32>(top - bottom, 2.0 * half_height);
    let ca = vec2<f32>(q.x - min(q.x, select(top, bottom, q.y < 0.0)), abs(q.y) - half_height);
    let cb = q - k1 + k2 * clamp(dot(k1 - q, k2) / dot(k2, k2), 0.0, 1.0);
    let s = select(1.0, -1.0, cb.x < 0.0 && ca.y < 0.0);
    return s * sqrt(min(dot(ca, ca), dot(cb, cb)));
}

/// A prism around the y axis, reaching `half_height` up and down, its ends flat: `sides`, a
/// whole number from 3, all alike, with corners `radius` from the axis. One side faces +z.
/// A nut's hole is `prism(p, radius, half_height, 6.0)`, `1.732 * radius` from side to side.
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
    return flat_ended(outline, p.y, half_height);
}

/// A wedge, or ramp: the lower half of a `box` of `half_size`, cut from its top edge at the
/// back, -z, down to its bottom edge at the front, +z.
fn wedge(p: vec3<f32>, half_size: vec3<f32>) -> f32 {
    let h = half_size.zy;
    let q = p.zy;
    // The nearest point on each side of the triangle, from the side to `q`.
    let bottom = q - vec2<f32>(clamp(q.x, -h.x, h.x), -h.y);
    let back = q - vec2<f32>(-h.x, clamp(q.y, -h.y, h.y));
    let down = vec2<f32>(h.x, -h.y);
    let slope = q - down * clamp(dot(q, down) / dot(down, down), -1.0, 1.0);
    let nearest = sqrt(min(dot(slope, slope), min(dot(bottom, bottom), dot(back, back))));
    let inside = q.x > -h.x && q.y > -h.y && dot(q, h.yx) < 0.0;
    return flat_ended(select(nearest, -nearest, inside), p.x, half_size.x);
}

/// A tube around the y axis, open at both ends: `radius` to its outside, with a wall
/// `thickness` thick inside that, reaching `half_height` up and down. A ring, a bushing, a
/// collar: `tube(p, 0.5, 0.1, 0.2)`.
fn tube(p: vec3<f32>, radius: f32, thickness: f32, half_height: f32) -> f32 {
    let half_wall = 0.5 * thickness;
    return flat_ended(abs(length(p.xz) - radius + half_wall) - half_wall, p.y, half_height);
}

// The solid that a flat shape makes along an axis, its ends flat: `outline` is the distance
// to the flat shape, and `along` how far along the axis from the solid's middle.
fn flat_ended(outline: f32, along: f32, half_height: f32) -> f32 {
    let q = vec2<f32>(outline, abs(along) - half_height);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0)));
}

/// An ellipsoid reaching `radii` from its centre along each axis. Not an exact distance:
/// right on its surface and close near it, less so far away and the more its radii differ.
fn ellipsoid(p: vec3<f32>, radii: vec3<f32>) -> f32 {
    let k0 = length(p / radii);
    let k1 = length(p / (radii * radii));
    // At the centre the formula is 0 / 0; the deepest a point can be is the smallest radius.
    let centre = -min(radii.x, min(radii.y, radii.z));
    return select(k0 * (k0 - 1.0) / max(k1, 1e-20), centre, k1 < 1e-12);
}

/// The half-space below a plane: negative where `dot(p, normal) < offset`, so `normal`, a
/// unit vector, points out of it. To cut a shape flat at height `h` on y, removing what is
/// below: `op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), h))`.
fn plane(p: vec3<f32>, normal: vec3<f32>, offset: f32) -> f32 {
    return dot(p, normal) - offset;
}

/// The shape `d` hollowed: a wall `thickness` model units thick just inside its surface,
/// so its outside stays where it was. Exact only while `d` is a true distance; a wall
/// thinner than a few voxels breaks up. `return shell(d, 0.2);`. Put a step that
/// cuts the shape before the step that hollows it to give the cut face a wall; cut after,
/// and the cut is left open.
fn shell(d: f32, thickness: f32) -> f32 {
    return max(d, -d - thickness);
}

/// The model `d` and a `shape` put together as `operation` says: 0 is their union, 1 the
/// subtraction of the shape and 2 their intersection, for a step to offer as a choice. The seam is
/// rounded over about `blend` model units, or sharp at 0.
fn combine(d: f32, shape: f32, operation: u32, blend: f32) -> f32 {
    // The union is the one worked out: the others are it, turned inside out.
    let a = select(-d, d, operation == 0u);
    let b = select(shape, -shape, operation == 2u);
    let sharp = op_union(a, b);
    let joined = select(sharp, op_smooth_union(a, b, max(blend, 1e-20)), blend > 0.0);
    return select(-joined, joined, operation == 0u);
}

/// Inside either.
fn op_union(a: f32, b: f32) -> f32 {
    return min(a, b);
}

/// Inside both.
fn op_intersection(a: f32, b: f32) -> f32 {
    return max(a, b);
}

/// Inside `a` but not `b`.
fn op_difference(a: f32, b: f32) -> f32 {
    return max(a, -b);
}

/// Like `op_union`, with the seam rounded over about `k` model units.
fn op_smooth_union(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

/// Like `op_intersection`, with the seam rounded over about `k` model units.
fn op_smooth_intersection(a: f32, b: f32, k: f32) -> f32 {
    return -op_smooth_union(-a, -b, k);
}

/// Like `op_difference`, with the seam rounded over about `k` model units.
fn op_smooth_difference(a: f32, b: f32, k: f32) -> f32 {
    return op_smooth_intersection(a, -b, k);
}
