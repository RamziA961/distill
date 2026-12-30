// Draws a ring around each problem of a mesh. Up close, it has the same size on the screen from any
// distance, because many problems are far too small to be seen themselves. From further away the
// rings shrink to dots, so that they do not cover the whole model.
//
// Each ring is a square whose four corners are all at the problem's position. The vertex shader moves
// them apart by a number of pixels, and the fragment shader leaves out what is not part of the ring.

import bevy_pbr::render::{
    mesh_bindings::mesh,
    mesh_functions::{get_world_from_local, mesh_position_local_to_clip},
    mesh_view_bindings::view,
};

struct Rings {
    color: vec4<f32>,
    // The number of the ring that the user is looking at, or -1. It is white and larger than the
    // others.
    picked: i32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> rings: Rings;

// The radius of a ring in the world, where a model is about 2 long, and its limits in pixels.
const RADIUS: f32 = 0.02;
const SMALLEST: f32 = 2.0;
const LARGEST: f32 = 9.0;
const PICKED: f32 = 15.0;
// In pixels.
const THICKNESS: f32 = 2.5;
// How far below the surface a ring can still be seen, in the world. This is a few voxels, because a
// problem can lie inside a thin part, where its two sides touch.
const THROUGH: f32 = 0.015;

struct Corner {
    @builtin(position) position: vec4<f32>,
    // From -1 to 1 across the square.
    @location(0) across: vec2<f32>,
    @location(1) color: vec3<f32>,
    // In pixels.
    @location(2) radius: f32,
}

@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) center: vec3<f32>,
    @location(2) across: vec2<f32>,
) -> Corner {
    var position = mesh_position_local_to_clip(get_world_from_local(instance), vec4<f32>(center, 1.0));
    // How many pixels something in the world has there that is 1 long. W is the distance from the
    // camera.
    let pixels = view.clip_from_view[1][1] * view.viewport.w / 2.0 / position.w;
    // Other meshes can come before this one in the same buffer. Each ring has four corners.
    let ring = (index - mesh[instance].first_vertex_index) / 4u;
    let is_picked = i32(ring) == rings.picked;
    let radius = select(clamp(RADIUS * pixels, SMALLEST, LARGEST), PICKED, is_picked);
    // The view is 2 wide and 2 high here, before the division by w.
    let across_view = across * radius * 2.0 / view.viewport.zw * position.w;
    position = vec4<f32>(position.xy + across_view, position.zw);
    // Draw the ring as if it were closer to the camera, so that the surface around the problem does
    // not cover it. The depth is reversed, so more is closer.
    let closer = min(max(radius / pixels, THROUGH), position.w * 0.5);
    position.z *= position.w / (position.w - closer);
    return Corner(position, across, select(rings.color.rgb, vec3<f32>(1.0), is_picked), radius);
}

@fragment
fn fragment(in: Corner) -> @location(0) vec4<f32> {
    let away = length(in.across) * in.radius;
    if (away > in.radius || away < in.radius - THICKNESS) {
        discard;
    }
    return vec4<f32>(in.color, 1.0);
}
