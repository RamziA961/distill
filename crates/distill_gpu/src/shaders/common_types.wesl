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

/// A field's value in model units, from its texel. Texels hold half floats in voxels: a
/// half float is finest near zero, where the surface is, and in voxels its range fits any
/// grid whatever the mesh's units. Mirrors `distill_gpu::sdf_texels`.
fn sdf_from_texel(texel: f32, grid: SdfGrid) -> f32 {
    return texel * grid.voxel_size;
}

/// The texel that holds `d`, a field's value in model units: see `sdf_from_texel`.
///
/// Rounded to the nearest half float here, ties to even, as `half::f16::from_f32` does on
/// the CPU, rather than left to the GPU: some GPUs truncate as they store, which loses up
/// to a whole half-float step, and a step that passes a value through then lowers it a
/// step each time, as `d * voxel_size / voxel_size` can come out just under `d`. Rounded,
/// a value passed through is kept exactly, and every GPU stores the same.
fn sdf_to_texel(d: f32, grid: SdfGrid) -> f32 {
    let bits = bitcast<u32>(d / grid.voxel_size);
    // A half float keeps 10 of a float's 23 fraction bits. Below the half floats'
    // smallest normal value, 2^-14 voxels, it keeps fewer, and the GPU's rounding there
    // moves a value by under 2^-24 voxels.
    let rounded = (bits + 0xfffu + ((bits >> 13u) & 1u)) & 0xffffe000u;
    return bitcast<f32>(rounded);
}

/// Struct representing the result of a ray-AABB intersection
struct RayHit {
    tmin: f32,   // Distance along the ray to the entry point of the AABB
    tmax: f32,   // Distance along the ray to the exit point of the AABB
    hit: bool,   // True if the ray intersects the AABB, false otherwise
}

/// A BVH node's triangles summed for fast winding numbers: their summed area-weighted
/// normal at their area-weighted centroid, and a radius around it that holds them.
/// Mirrors `distill_core::GpuDipole`.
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
