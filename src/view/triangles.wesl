// Draws a mesh so that every triangle can be told from its neighbours. Each has one shade,
// from the way it faces. The insides, which show through a hole or once the camera is in the model,
// are darker.
//
// The edges of the triangles are drawn as well, if they are wanted. The three corners of a triangle
// follow each other in the mesh, so the vertex shader can give each a number of its own. From these,
// the fragment shader works out how far a pixel is from each edge. The edges fade away where the
// triangles are only a few pixels wide, because they would cover the whole surface there. This goes by
// the usual size of a triangle, so that neighbours fade alike. A triangle that is much larger than
// usual keeps its edges for longer.

import bevy_pbr::render::{
    mesh_bindings::mesh,
    mesh_functions::{get_world_from_local, mesh_position_local_to_world},
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
};

struct Look {
    // The outside of the mesh.
    color: vec4<f32>,
    // 1 to draw the edges of the triangles, or 0.
    edges: f32,
    // About how long an edge is, in the units of the mesh.
    edge_length: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> look: Look;

// How bright the inside is, compared to the outside.
const INSIDE: f32 = 0.48;
const EDGE: vec3<f32> = vec3<f32>(0.01, 0.013, 0.018);

// How far an edge reaches into the triangles on both sides of it, in pixels.
const HALF_WIDTH: f32 = 0.6;
// How long an edge looks where the edges start to show, and where they show fully, in pixels.
const FAINT: f32 = 2.0;
const FULL: f32 = 8.0;
// How much of its own size counts for a triangle that is larger than usual.
const OWN_SIZE: f32 = 0.4;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    // One for each corner: 1 there, and 0 along the edge between the other two.
    @location(1) nearness: vec3<f32>,
    // How many pixels an edge of the usual length has here, seen from the front.
    @location(2) edge_pixels: f32,
}

@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) corner: vec3<f32>,
) -> Corner {
    let world = mesh_position_local_to_world(get_world_from_local(instance), vec4<f32>(corner, 1.0));
    // Other meshes can come before this one in the same buffer.
    let which = (index - mesh[instance].first_vertex_index) % 3u;
    let nearness = vec3<f32>(vec3<u32>(which) == vec3<u32>(0u, 1u, 2u));
    let position = position_world_to_clip(world.xyz);
    // The scale of the mesh is the same in every direction. W is the distance from the camera.
    let scale = length(get_world_from_local(instance)[0].xyz);
    let pixels = view.clip_from_view[1][1] * view.viewport.w / 2.0 / position.w;
    return Corner(position, world.xyz, nearness, look.edge_length * scale * pixels);
}

// How much of a pixel the edges of its triangle cover, from 0 to 1.
fn edge_cover(nearness: vec3<f32>) -> f32 {
    let across = dpdx(nearness);
    let down = dpdy(nearness);
    // How much each changes from one pixel to the next.
    let change = max(sqrt(across * across + down * down), vec3<f32>(1e-6));
    let pixels = nearness / change;
    let nearest = min(pixels.x, min(pixels.y, pixels.z));
    return saturate(HALF_WIDTH + 0.5 - nearest);
}

// How long the edges of this triangle look, in pixels, from its area.
fn own_edge_pixels(nearness: vec3<f32>) -> f32 {
    let across = dpdx(nearness);
    let down = dpdy(nearness);
    // This is 1 over twice the area.
    let turn = abs(across.x * down.y - across.y * down.x);
    return 1.0 / sqrt(max(turn, 1e-12));
}

@fragment
fn fragment(in: Corner, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    let towards_camera = normalize(view.world_position - in.world);
    // The way the triangle faces, from how the position changes between pixels.
    var normal = normalize(cross(dpdx(in.world), dpdy(in.world)));
    normal *= select(-1.0, 1.0, dot(normal, towards_camera) >= 0.0);

    // One light is at the camera, and one above it to the side, so that no two directions look alike.
    let side = normalize(towards_camera + vec3<f32>(0.5, 0.9, 0.2));
    let light = 0.12 + 0.4 * saturate(dot(normal, towards_camera)) + 0.5 * saturate(dot(normal, side));
    let color = look.color.rgb * select(INSIDE, 1.0, is_front) * light;
    // A triangle seen from the side looks smaller.
    let usual = in.edge_pixels * sqrt(saturate(dot(normal, towards_camera)));
    let edge_pixels = max(usual, OWN_SIZE * own_edge_pixels(in.nearness));
    let edge = look.edges * edge_cover(in.nearness) * smoothstep(FAINT, FULL, edge_pixels);
    return vec4<f32>(mix(color, EDGE, edge), 1.0);
}
