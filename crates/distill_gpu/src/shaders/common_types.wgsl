#define_import_path distill::common_types

struct Triangle {
    a: vec3<f32>,
    b: vec3<f32>,
    c: vec3<f32>,
}

struct Box3 {
    min: vec3<f32>,
    max: vec3<f32>,
}

/// A cube of `resolution`³ cubic voxels, each `voxel_size` wide, starting at `min`.
/// Mirrors `distill_core::SdfGrid`.
struct SdfGrid {
    min: vec3<f32>,
    voxel_size: f32,
    resolution: u32,
}

/// Struct representing the result of a ray-AABB intersection
struct RayHit {
    tmin: f32,   // Distance along the ray to the entry point of the AABB
    tmax: f32,   // Distance along the ray to the exit point of the AABB
    hit: bool,   // True if the ray intersects the AABB, false otherwise
}

struct BvhNode {
    aabb: Box3,
    left_index: u32,
    right_index: u32,
    triangle_count: u32,
}
