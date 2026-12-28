// The views that the raymarcher draws. Each is a function that is given the fragment's ray, and
// discards the fragment if the ray shows nothing.
//
// - The shaded view shows the surface. The thin-wall view is the same, but colours the surface
//   where the wall behind it is thin.
// - The step-count view colours every ray through the grid by how many times it sampled the
//   field.
// - The sign view shades every ray by how much of it is inside the solid.

import distill_bevy::raymarch::{
    field::{field_value, grid, sdf_normal, voxel_coord},
    march::{Inside, Trace, inside_length, sphere_trace, wall_thickness},
    ray::{Output, Ray, drawn_at, local_from_world, ray_at, world_from_local},
};

import bevy_pbr::{
    render::forward_io::VertexOutput,
    render::mesh_view_bindings::view,
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

// Walls thinner than this are marked in the thin-wall view, in the grid's units. It is 0 until a
// model has set it, and then no wall is marked.
@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var<uniform> thin_wall: f32;

// Where the ray first meets the surface, within the part that the section keeps.
fn trace(ray: Ray) -> Trace {
    if (ray.t_start > ray.t_end) {
        return Trace(-1.0, 0u);
    }
    let hit = sphere_trace(ray_at(ray, ray.t_start), ray.dir, ray.t_end - ray.t_start);
    var found = hit;
    if (hit.t >= 0.0) {
        found.t = ray.t_start + hit.t;
    }
    return found;
}

// The surface that the ray meets, lit, in the material's base colour. With `thin_walls`, for the
// thin-wall view, it is coloured where the wall behind it is thin.
fn shaded_view(in: VertexOutput, is_front: bool, ray: Ray, thin_walls: bool) -> Output {
    let t = trace(ray).t;
    if (t < 0.0) {
        discard;
    }
    let p_local = ray_at(ray, t);
    let p_world = (world_from_local * vec4<f32>(p_local, 1.0)).xyz;
    // Normals are transformed by the inverse transpose of world_from_local, which is the
    // transpose of local_from_world. With w = 0, the translation has no effect.
    let n_local = sdf_normal(p_local);
    let n_world = normalize((vec4<f32>(n_local, 0.0) * local_from_world).xyz);

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    if (thin_walls && thin_wall > 0.0) {
        let thickness = wall_thickness(p_local, n_local, thin_wall);
        pbr_input.material.base_color =
            thin_wall_color(thickness, thin_wall, pbr_input.material.base_color);
    }
    pbr_input.world_position = vec4<f32>(p_world, 1.0);
    pbr_input.world_normal = n_world;
    pbr_input.N = n_world;
    pbr_input.V = normalize(view.world_position - p_world);
    let color = main_pass_post_lighting_processing(pbr_input, apply_pbr_lighting(pbr_input));
    return drawn_at(color, p_local);
}

// Every ray through the grid costs something, so rays that hit nothing are drawn too, at the far
// side of the box.
fn step_count_view(ray: Ray) -> Output {
    let found = trace(ray);
    var p_local = ray.far;
    if (found.t >= 0.0) {
        p_local = ray_at(ray, found.t);
    }
    return drawn_at(step_count_color(found.samples), p_local);
}

// This is drawn where the ray first goes inside the solid. If the ray is only inside at the
// grid's edge, it is drawn at the far side. If it stays outside, the fragment is discarded.
fn sign_view(ray: Ray) -> Output {
    var inside = Inside(0.0, -1.0);
    if (ray.t_start <= ray.t_end) {
        inside = inside_length(ray_at(ray, ray.t_start), ray.dir, ray.t_end - ray.t_start);
    }
    // Look where the ray enters the grid, unless the camera is inside it, and where it leaves.
    let entering_inside = ray.t_in > 0.0 && field_value(voxel_coord(ray_at(ray, ray.t_in))) < 0.0;
    let inside_at_edge = entering_inside || field_value(voxel_coord(ray_at(ray, ray.t_out))) < 0.0;
    if (inside.length <= 0.0 && !inside_at_edge) {
        discard;
    }
    var p_local = ray.far;
    if (inside.t_first >= 0.0) {
        p_local = ray_at(ray, ray.t_start + inside.t_first);
    }
    return drawn_at(sign_color(inside.length / grid.voxel_size, inside_at_edge), p_local);
}

// The number of samples of the field at which the step-count view is completely red. Must match
// `STEP_COUNT_SCALE` in Rust.
const STEP_COUNT_SCALE: f32 = 128.0;

// The colour for `samples`, from blue for none, through green, to red for STEP_COUNT_SCALE or
// more, in linear light. Red minus blue rises steadily with the count, so the count can be read
// back from the colour.
fn step_count_color(samples: u32) -> vec4<f32> {
    let h = clamp(f32(samples) / STEP_COUNT_SCALE, 0.0, 1.0);
    return vec4<f32>(h, 4.0 * h * (1.0 - h), 1.0 - h, 1.0);
}

// The surface's base colour in the thin-wall view, before lighting. This is `base` where the
// wall is at least `threshold` thick. Thinner walls go from yellow near `threshold`, through
// orange, to red for the thinnest.
fn thin_wall_color(thickness: f32, threshold: f32, base: vec4<f32>) -> vec4<f32> {
    if (thickness >= threshold) {
        return base;
    }
    let h = clamp(thickness / threshold, 0.0, 1.0);
    return vec4<f32>(1.0, 0.85 * h, 0.0, 1.0);
}

// The length inside the solid, in voxels, at which the sign view is two thirds of the way to its
// thick colour. Must match `SIGN_SCALE_VOXELS` in Rust, and the colours must match
// `SIGN_*_COLOR`.
const SIGN_SCALE_VOXELS: f32 = 16.0;
const SIGN_THIN_COLOR: vec3<f32> = vec3<f32>(0.02, 0.06, 0.25);
const SIGN_THICK_COLOR: vec3<f32> = vec3<f32>(0.85, 0.95, 1.0);
const SIGN_EDGE_COLOR: vec3<f32> = vec3<f32>(1.0, 0.1, 0.05);

// The sign view's colour for a ray with `voxels` inside the solid, in linear light. It changes
// from the thin colour to the thick one, in the same way as light fades in tinted glass. It is
// red if the ray was inside where it entered or left the grid, which means that a sign is wrong.
fn sign_color(voxels: f32, inside_at_edge: bool) -> vec4<f32> {
    if (inside_at_edge) {
        return vec4<f32>(SIGN_EDGE_COLOR, 1.0);
    }
    let h = 1.0 - exp(-voxels / SIGN_SCALE_VOXELS);
    return vec4<f32>(mix(SIGN_THIN_COLOR, SIGN_THICK_COLOR, h), 1.0);
}
