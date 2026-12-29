// Draws the section plane, which shows the field where the plane crosses the grid. It is blue
// inside the solid and orange outside, and darker away from the surface. There is a dark line
// for every SECTION_CONTOUR_VOXELS voxels of distance, and a white line on the surface.
//
// The plane is opaque inside the solid, where the raymarcher draws nothing. It is partly
// transparent outside, so that the rest of the model can be seen behind it. The field is bound
// in the same way as in the raymarcher, but read more exactly, because the lines also show it far
// from the surface.

import distill::sparse::field_sample;
import distill_bevy::raymarch::field::{grid, grid_extent, voxel_coord};
import bevy_pbr::render::forward_io::VertexOutput;

// Converts world space to the grid's space.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var<uniform> local_from_world: mat4x4<f32>;

// The distance between the lines, in voxels. Must match `SECTION_CONTOUR_VOXELS` in Rust.
const SECTION_CONTOUR_VOXELS: f32 = 8.0;
// How opaque the plane is outside the solid.
const OUTSIDE_ALPHA: f32 = 0.5;

// Must match `SECTION_INSIDE_COLOR` and `SECTION_OUTSIDE_COLOR` in Rust.
const INSIDE_COLOR: vec3<f32> = vec3<f32>(0.10, 0.30, 0.90);
const OUTSIDE_COLOR: vec3<f32> = vec3<f32>(0.95, 0.45, 0.10);

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = (local_from_world * in.world_position).xyz;
    // The plane is large enough to cross the grid at any angle, so only draw the part inside the
    // grid.
    if (any(p < grid.min) || any(p > grid.min + grid_extent())) {
        discard;
    }
    let d = field_sample(voxel_coord(p)) * grid.voxel_size;
    // How much the field changes over one pixel here. With this, the lines stay about a pixel
    // wide, however far away or tilted the plane is.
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
