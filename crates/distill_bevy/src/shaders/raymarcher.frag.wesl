// Draws an SDF by marching rays through it, inside a box that covers the grid. This runs on the
// box's back faces, as its front faces are culled, so it works with the camera outside or inside
// the box. Each view writes the depth of what it draws, not that of the box. If the section is
// on, only the part of each ray that it keeps is marched.
//
// This module only finds the ray for each fragment and passes it to the view. The rest is in
// these modules:
//
// - `raymarch::field`: the field, and how it is sampled.
// - `raymarch::march`: the marches.
// - `raymarch::section`: how the section shortens a ray.
// - `raymarch::ray`: the ray, and how a view writes its colour and depth.
// - `raymarch::views`: the views themselves.

import distill::common_types::Box3;
import distill::util_fns::ray_aabb_intersect;
import distill_bevy::raymarch::{
    field::{grid, grid_extent},
    ray::{Output, Ray, local_from_world},
    section::clip_to_section,
    views::{shaded_view, sign_view, step_count_view},
};

import bevy_pbr::{render::forward_io::VertexOutput, render::mesh_view_bindings::view};

// Each view is an entry point of its own, and the preview's material chooses one. The GPU is then
// only given the code of the view that it draws. With the code of all of them, some GPUs, such as
// Apple's, take several times as long.

@fragment
fn draw_shaded(in: VertexOutput, @builtin(front_facing) is_front: bool) -> Output {
    return shaded_view(in, is_front, ray_through(in), false);
}

@fragment
fn draw_thin_walls(in: VertexOutput, @builtin(front_facing) is_front: bool) -> Output {
    return shaded_view(in, is_front, ray_through(in), true);
}

@fragment
fn draw_step_count(in: VertexOutput) -> Output {
    return step_count_view(ray_through(in));
}

@fragment
fn draw_sign(in: VertexOutput) -> Output {
    return sign_view(ray_through(in));
}

// The ray from the camera through this fragment, in the grid's space. If it misses the grid, the
// fragment is discarded.
fn ray_through(in: VertexOutput) -> Ray {
    let camera_local = (local_from_world * vec4<f32>(view.world_position, 1.0)).xyz;
    let through_local = (local_from_world * in.world_position).xyz;
    let dir = normalize(through_local - camera_local);

    let bounds = Box3(grid.min, grid.min + grid_extent());
    let span = ray_aabb_intersect(camera_local, dir, bounds);
    if (!span.hit) {
        discard;
    }
    let kept = clip_to_section(camera_local, dir, span.tmin, span.tmax);
    return Ray(
        camera_local,
        dir,
        through_local,
        span.tmin,
        span.tmax,
        kept.t_start,
        kept.t_end,
    );
}
