// Draws triangles and lines in one colour: those of a mesh that are wrong, the edges of a solid, and a
// face of it that the user has chosen. They lie in the surface, so they are drawn as if they were a
// little closer to the camera. The surface can show through the colour.

import bevy_pbr::render::mesh_functions::{get_world_from_local, mesh_position_local_to_clip};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> color: vec4<f32>;

// How much closer, as a part of the distance to the camera.
const CLOSER: f32 = 0.0005;

@vertex
fn vertex(
    @builtin(instance_index) instance: u32,
    @location(0) corner: vec3<f32>,
) -> @builtin(position) vec4<f32> {
    var position = mesh_position_local_to_clip(get_world_from_local(instance), vec4<f32>(corner, 1.0));
    // The depth is reversed, so more is closer.
    position.z *= 1.0 + CLOSER;
    return position;
}

@fragment
fn fragment() -> @location(0) vec4<f32> {
    return color;
}
