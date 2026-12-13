// Writes a sparse field out as a dense 3D texture, a part of its layers along z at a time.

import package::common_types::sdf_to_texel;
import package::sparse::field_at;
import package::sparse_field::grid;

// The layers along z this dispatch writes.
struct Layers {
    first: u32,
    end: u32,
}

@group(1) @binding(0)
var<uniform> layers: Layers;

@group(1) @binding(1)
var sdf: texture_storage_3d<r16float, write>;

@compute @workgroup_size(4, 4, 4)
fn densify(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let id = invocation + vec3<u32>(0u, 0u, layers.first);
    if (any(id >= grid.resolution) || id.z >= layers.end) {
        return;
    }
    // Rounded as every value written is; a brick's value is kept as it is.
    let value = sdf_to_texel(field_at(id) * grid.voxel_size, grid);
    textureStore(sdf, id, vec4<f32>(value, 0.0, 0.0, 0.0));
}
