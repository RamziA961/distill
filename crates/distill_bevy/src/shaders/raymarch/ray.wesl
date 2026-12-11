// The ray each fragment of the raymarcher marches, in the grid's space, and how a view
// writes what it found along it: a colour and the depth of the point it stands for.

import bevy_pbr::render::mesh_view_bindings::view;

// Maps world space to the grid's space and back. Updated when the entity moves.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var<uniform> local_from_world: mat4x4<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var<uniform> world_from_local: mat4x4<f32>;

// The ray from the camera through a fragment: `origin + dir * t`, in the grid's space. It
// crosses the grid from `t_in` to `t_out`, and the section keeps `t_start` to `t_end` of
// it, an empty part when `t_start > t_end`. `far` is the fragment itself, on the far side
// of the proxy cuboid, where a view draws a ray that met nothing to stand at.
struct Ray {
    origin: vec3<f32>,
    dir: vec3<f32>,
    far: vec3<f32>,
    t_in: f32,
    t_out: f32,
    t_start: f32,
    t_end: f32,
}

fn ray_at(ray: Ray, t: f32) -> vec3<f32> {
    return ray.origin + ray.dir * t;
}

struct Output {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

// `color` drawn at `p_local`, a point in the grid's space, so it hides what lies behind it
// and is hidden by what lies in front.
fn drawn_at(color: vec4<f32>, p_local: vec3<f32>) -> Output {
    var out: Output;
    out.color = color;
    let clip = view.clip_from_world * world_from_local * vec4<f32>(p_local, 1.0);
    out.depth = clip.z / clip.w;
    return out;
}
