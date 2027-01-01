// The types that several shaders share: a mesh's triangles and the tree that finds them quickly,
// the grid of a field, and a ray's hit.
//
// The types that the CPU uploads have the same layout as the Rust types that they mirror. This also
// has the functions that turn a field's values into what a texture holds, and back.

struct Triangle {
    a: vec3<f32>,
    b: vec3<f32>,
    c: vec3<f32>,
}

struct Box3 {
    min: vec3<f32>,
    max: vec3<f32>,
}

/// A box of `resolution.x × resolution.y × resolution.z` cubic voxels, each `voxel_size`
/// wide, starting at `min`. Mirrors `distill_core::SdfGrid`.
struct SdfGrid {
    min: vec3<f32>,
    voxel_size: f32,
    resolution: vec3<u32>,
}

/// Converts a texel to the field's value in model units. Texels hold half floats, in voxels. A
/// half float is most precise near zero, which is where the surface is, and because the values
/// are in voxels, its range fits any grid, whatever the mesh's units are. Mirrors
/// `distill_gpu::sdf_texels`.
fn sdf_from_texel(texel: f32, grid: SdfGrid) -> f32 {
    return texel * grid.voxel_size;
}

/// Converts `d`, a field's value in model units, to the texel that holds it: see
/// `sdf_from_texel`.
///
/// The value is rounded here to the nearest half float, with ties to even, as
/// `half::f16::from_f32` does on the CPU. This is not left to the GPU, because some GPUs cut the
/// value off when they store it, which can lose a whole half-float step. `d * voxel_size /
/// voxel_size` can come out just below `d`, so every step that only passes a value through would
/// then lower it by one half-float step. With rounding, a value that is passed through stays
/// exactly the same, and every GPU stores the same value.
fn sdf_to_texel(d: f32, grid: SdfGrid) -> f32 {
    let bits = bitcast<u32>(d / grid.voxel_size);
    // A half float keeps 10 of a float's 23 fraction bits. It keeps fewer below its smallest
    // normal value, 2^-14 voxels. The GPU does the rounding there, which changes a value by less
    // than 2^-24 voxels.
    let rounded = (bits + 0xfffu + ((bits >> 13u) & 1u)) & 0xffffe000u;
    return bitcast<f32>(rounded);
}

/// The result of intersecting a ray with an axis-aligned box.
struct RayHit {
    tmin: f32,   // Distance along the ray to the entry point of the AABB
    tmax: f32,   // Distance along the ray to the exit point of the AABB
    hit: bool,   // True if the ray intersects the AABB, false otherwise
}

/// The triangles of a BVH node, summed up for fast winding numbers: the sum of their
/// area-weighted normals, placed at their area-weighted centroid, and a radius around that point
/// that contains them all. Mirrors `distill_core::GpuDipole`.
struct Dipole {
    center: vec3<f32>,
    radius: f32,
    area_normal: vec3<f32>,
    area: f32,
}

struct BvhNode {
    aabb: Box3,
    left_index: u32,
    right_index: u32,
    triangle_count: u32,
}
