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

/// The half-space below a plane: negative where `dot(p, normal) < offset`, so `normal`, a
/// unit vector, points out of it. To cut a shape flat at height `h` on y, removing what is
/// below: `op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), h))`.
fn plane(p: vec3<f32>, normal: vec3<f32>, offset: f32) -> f32 {
    return dot(p, normal) - offset;
}

/// The shape `d` hollowed: a wall `thickness` model units thick just inside its surface,
/// so its outside stays where it was. Exact only while `d` is a true distance; a wall
/// thinner than a few voxels breaks up. `return shell(d, 0.2);`. Cut a shape before
/// hollowing it to give the cut face a wall; cut after, and the cut is left open.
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
