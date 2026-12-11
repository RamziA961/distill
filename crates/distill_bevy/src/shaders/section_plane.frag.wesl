// Draws the section plane: the field where the plane crosses the grid, blue inside the solid
// and orange outside, darker away from the surface, with a dark line every
// SECTION_CONTOUR_VOXELS voxels of distance and a white line on the surface. It is opaque
// inside the solid, where the raymarcher draws nothing, and partly see-through outside, so
// the kept model shows behind it. The field is bound and sampled as the raymarcher does.

import distill_bevy::raymarch::field::{grid, grid_extent, sdf};
import bevy_pbr::render::forward_io::VertexOutput;

// Maps world space to the grid's space.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var<uniform> local_from_world: mat4x4<f32>;

// Distance between the lines, in voxels. Kept in step with `SECTION_CONTOUR_VOXELS` in Rust.
const SECTION_CONTOUR_VOXELS: f32 = 8.0;
// How opaque the plane is outside the solid.
const OUTSIDE_ALPHA: f32 = 0.5;

// Kept in step with `SECTION_INSIDE_COLOR` and `SECTION_OUTSIDE_COLOR` in Rust.
const INSIDE_COLOR: vec3<f32> = vec3<f32>(0.10, 0.30, 0.90);
const OUTSIDE_COLOR: vec3<f32> = vec3<f32>(0.95, 0.45, 0.10);

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = (local_from_world * in.world_position).xyz;
    // The plane is made big enough to cross the grid however it is tilted; only the part
    // inside the grid is drawn.
    if (any(p < grid.min) || any(p > grid.min + grid_extent())) {
        discard;
    }
    let d = sdf(p);
    // How much the field changes across a pixel here, so lines stay about a pixel wide
    // however far and however slanted the plane is.
    let pixel = max(fwidth(d), 1e-6);

    let inside = d < 0.0;
    let size = grid_extent();
    let fade = 1.0 - 0.7 * clamp(abs(d) / (0.25 * max(size.x, max(size.y, size.z))), 0.0, 1.0);
    var color = select(OUTSIDE_COLOR, INSIDE_COLOR, inside) * fade;

    let spacing = SECTION_CONTOUR_VOXELS * grid.voxel_size;
    let to_contour = abs(fract(d / spacing + 0.5) - 0.5) * spacing;
    color *= 1.0 - 0.6 * (1.0 - smoothstep(0.0, pixel, to_contour));

    let surface = 1.0 - smoothstep(pixel, 2.0 * pixel, abs(d));
    color = mix(color, vec3<f32>(1.0), surface);
    let alpha = max(select(OUTSIDE_ALPHA, 1.0, inside), surface);
    return vec4<f32>(color, alpha);
}
