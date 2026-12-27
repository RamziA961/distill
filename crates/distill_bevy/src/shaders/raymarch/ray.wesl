// The ray that the raymarcher marches for each fragment, in the grid's space. Also how a view
// writes what it found: a colour, and the depth of the point that the colour belongs to.

import bevy_pbr::render::mesh_view_bindings::view;

// Converts from world space to the grid's space, and back. Updated when the entity moves.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var<uniform> local_from_world: mat4x4<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var<uniform> world_from_local: mat4x4<f32>;

// The ray from the camera through a fragment, `origin + dir * t`, in the grid's space. It is in
// the grid from `t_in` to `t_out`. The section keeps the part from `t_start` to `t_end`, which
// is empty if `t_start > t_end`. `far` is the fragment itself, on the far side of the box. A
// view uses it as the position of a ray that met nothing.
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

// Draws `color` at `p_local`, a point in the grid's space. It then covers what lies behind that
// point, and is covered by what lies in front of it.
fn drawn_at(color: vec4<f32>, p_local: vec3<f32>) -> Output {
    var out: Output;
    out.color = color;
    let clip = view.clip_from_world * world_from_local * vec4<f32>(p_local, 1.0);
    out.depth = clip.z / clip.w;
    return out;
}
