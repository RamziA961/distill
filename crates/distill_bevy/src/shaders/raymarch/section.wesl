// The section as the raymarcher sees it: a half-space that is cut away, which shortens the
// part of each ray that is marched. The plane itself is drawn by its own entity.

import distill_bevy::raymarch::field::{grid, grid_side};

// A plane facing `direction`, `position` of the way across the grid along it, from where
// it first touches the grid to where it last does. The side `direction` points to is cut
// away, or the other side when `flipped` is 1. Kept in step with `SectionView::point`.
struct Section {
    direction: vec3<f32>,
    enabled: u32,
    position: f32,
    flipped: u32,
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
    let side = grid_side();
    let centre = grid.min + vec3<f32>(0.5 * side);
    let extent = side * dot(abs(section.direction), vec3<f32>(1.0));
    let point = centre + section.direction * (section.position - 0.5) * extent;
    let normal = select(section.direction, -section.direction, section.flipped != 0u);
    let past_origin = dot(normal, origin - point);
    let past_rate = dot(normal, dir);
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
