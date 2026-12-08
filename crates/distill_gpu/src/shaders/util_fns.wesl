import package::common_types::{Box3, RayHit};

/// Ray-AABB intersection using the slab method (vectorized min/max approach).
///
/// This function computes whether a ray intersects an axis-aligned bounding box (AABB)
/// and, if so, the distances along the ray where it enters and exits the box.
fn ray_aabb_intersect(origin: vec3<f32>, dir: vec3<f32>, box: Box3) -> RayHit {
    // Calculate t values for intersection with slabs
    let t1 = (box.min - origin) / dir;
    let t2 = (box.max - origin) / dir;

    // Calculate per-axis near and far intersection t-values
    let t_near = min(t1, t2);
    let t_far = max(t1, t2);

    // Calculate overall entry and exit t-values
    // We use a specific t_min_ray_start (e.g., 0.0) if the ray is a segment
    let t_min_ray_start = 0.0; 
    var tmin = max(max(t_near.x, t_near.y), t_near.z);
    var tmax = min(min(t_far.x, t_far.y), t_far.z);

    // Ensure the intersection starts at or after the ray's origin (t >= 0.0)
    tmin = max(tmin, t_min_ray_start);

    // Ray intersects if tmin is less than tmax
    let hit = (tmin <= tmax);

    return RayHit(tmin, tmax, hit);
}
