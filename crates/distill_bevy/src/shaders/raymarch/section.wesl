// The section as the raymarcher sees it: a half-space that is cut away, which shortens the
// part of each ray that is marched. The plane itself is drawn by its own entity.

import distill_bevy::raymarch::field::{grid, grid_side};

// A plane square to an axis of the grid's space, `position` of the way across the grid.
// The side `normal` points to is cut away.
struct Section {
    normal: vec3<f32>,
    enabled: u32,
    position: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(106)
var<uniform> section: Section;

// The part of a ray that is kept, from `t_start` to `t_end`; empty when `t_start > t_end`.
struct Kept {
    t_start: f32,
    t_end: f32,
}

// The part of the ray `origin + dir * t`, for t from `t_start` to `t_end`, that the section
// does not cut away.
fn clip_to_section(origin: vec3<f32>, dir: vec3<f32>, t_start: f32, t_end: f32) -> Kept {
    var kept = Kept(t_start, t_end);
    if (section.enabled == 0u) {
        return kept;
    }
    // How far past the plane, towards the side cut away, the ray is at its origin, and how
    // fast that changes along it.
    let axis = abs(section.normal);
    let plane = dot(axis, grid.min) + section.position * grid_side();
    let past_origin = dot(section.normal, origin) - dot(section.normal, axis) * plane;
    let past_rate = dot(section.normal, dir);
    if (abs(past_rate) < 1e-7) {
        // Parallel to the plane: all kept or all cut away.
        if (past_origin > 0.0) {
            kept.t_end = kept.t_start - 1.0;
        }
        return kept;
    }
    let t_plane = -past_origin / past_rate;
    if (past_rate < 0.0) {
        // Comes out of the side cut away.
        kept.t_start = max(t_start, t_plane);
    } else {
        kept.t_end = min(t_end, t_plane);
    }
    return kept;
}
