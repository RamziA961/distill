// The section, as the raymarcher sees it. It cuts away everything on one side of a plane, which
// shortens the part of each ray that is marched. The plane itself is drawn by a separate entity.

import distill_bevy::raymarch::field::{grid, grid_extent};

// A plane that faces `direction`. `position` says how far through the grid it is in that
// direction, from where it first touches the grid to where it last does. The side that
// `direction` points to is cut away, or the other side if `flipped` is 1. Must match
// `SectionView::point`.
struct Section {
    direction: vec3<f32>,
    enabled: u32,
    position: f32,
    flipped: u32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(106)
var<uniform> section: Section;

// The part of a ray that is kept, from `t_start` to `t_end`. It is empty if `t_start > t_end`.
struct Kept {
    t_start: f32,
    t_end: f32,
}

// The part of the ray `origin + dir * t`, between `t_start` and `t_end`, that the section does
// not cut away.
fn clip_to_section(origin: vec3<f32>, dir: vec3<f32>, t_start: f32, t_end: f32) -> Kept {
    var kept = Kept(t_start, t_end);
    if (section.enabled == 0u) {
        return kept;
    }
    // How far the ray's origin is past the plane, towards the side that is cut away, and how
    // fast this changes along the ray.
    let size = grid_extent();
    let centre = grid.min + 0.5 * size;
    let extent = dot(abs(section.direction), size);
    let point = centre + section.direction * (section.position - 0.5) * extent;
    let normal = select(section.direction, -section.direction, section.flipped != 0u);
    let past_origin = dot(normal, origin - point);
    let past_rate = dot(normal, dir);
    if (abs(past_rate) < 1e-7) {
        // The ray is parallel to the plane, so either all of it is kept or all of it is cut
        // away.
        if (past_origin > 0.0) {
            kept.t_end = kept.t_start - 1.0;
        }
        return kept;
    }
    let t_plane = -past_origin / past_rate;
    if (past_rate < 0.0) {
        // The ray comes out of the side that is cut away.
        kept.t_start = max(t_start, t_plane);
    } else {
        kept.t_end = min(t_end, t_plane);
    }
    return kept;
}
