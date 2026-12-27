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

// What to draw: VIEW_SHADED, VIEW_STEP_COUNT, VIEW_THIN_WALLS or VIEW_SIGN.
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var<uniform> view_mode: u32;

const VIEW_SHADED: u32 = 0u;
const VIEW_STEP_COUNT: u32 = 1u;
const VIEW_THIN_WALLS: u32 = 2u;
const VIEW_SIGN: u32 = 3u;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> Output {
    // The ray from the camera through this fragment, in the grid's space.
    let camera_local = (local_from_world * vec4<f32>(view.world_position, 1.0)).xyz;
    let through_local = (local_from_world * in.world_position).xyz;
    let dir = normalize(through_local - camera_local);

    let bounds = Box3(grid.min, grid.min + grid_extent());
    let span = ray_aabb_intersect(camera_local, dir, bounds);
    if (!span.hit) {
        discard;
    }
    let kept = clip_to_section(camera_local, dir, span.tmin, span.tmax);
    let ray = Ray(
        camera_local,
        dir,
        through_local,
        span.tmin,
        span.tmax,
        kept.t_start,
        kept.t_end,
    );

    switch (view_mode) {
        case VIEW_STEP_COUNT: {
            return step_count_view(ray);
        }
        case VIEW_SIGN: {
            return sign_view(ray);
        }
        default: {
            return shaded_view(in, is_front, ray, view_mode == VIEW_THIN_WALLS);
        }
    }
}
