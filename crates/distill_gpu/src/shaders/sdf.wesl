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
/// thinner than a few voxels breaks up. `return shell(d, 0.2);`, and declare how deep it
/// reads `d`, `override depth: f32 = thickness;`, so the wall is exact. Put a step that
/// cuts the shape before the step that hollows it to give the cut face a wall; cut after,
/// and the cut is left open.
fn shell(d: f32, thickness: f32) -> f32 {
    return max(d, -d - thickness);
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
