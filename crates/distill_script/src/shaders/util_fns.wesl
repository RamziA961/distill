// Where a ray enters and leaves a box. The preview uses this to find the part of a ray that is
// inside the grid.

import package::common_types::{Box3, RayHit};

/// Intersects a ray with an axis-aligned bounding box (AABB), using the slab method.
///
/// The result says whether the ray hits the box and, if so, how far along the ray it enters and
/// leaves it.
fn ray_aabb_intersect(origin: vec3<f32>, dir: vec3<f32>, box: Box3) -> RayHit {
    // Find where the ray crosses the two planes of each axis.
    let t1 = (box.min - origin) / dir;
    let t2 = (box.max - origin) / dir;

    // Sort them into the near and the far crossing for each axis.
    let t_near = min(t1, t2);
    let t_far = max(t1, t2);

    // The ray is in the box from the last near crossing to the first far one. It starts at 0.
    let t_min_ray_start = 0.0; 
    var tmin = max(max(t_near.x, t_near.y), t_near.z);
    var tmax = min(min(t_far.x, t_far.y), t_far.z);

    // Do not count anything behind the ray's origin.
    tmin = max(tmin, t_min_ray_start);

    // The ray hits the box if it enters before it leaves.
    let hit = (tmin <= tmax);

    return RayHit(tmin, tmax, hit);
}
