// Colours for views that show what the march did rather than the surface it found, and
// for the thin-wall view.

// Samples of the field at which the step-count view is fully red. Kept in step with
// `STEP_COUNT_SCALE` in Rust.
const STEP_COUNT_SCALE: f32 = 128.0;

// `samples` on a ramp from blue (none) through green to red (STEP_COUNT_SCALE or more), in
// linear light. Red minus blue rises steadily with the count, so it can be read back.
fn step_count_color(samples: u32) -> vec4<f32> {
    let h = clamp(f32(samples) / STEP_COUNT_SCALE, 0.0, 1.0);
    return vec4<f32>(h, 4.0 * h * (1.0 - h), 1.0 - h, 1.0);
}

// The base colour of the surface in the thin-wall view, before lighting: `base` where the
// wall is at least `threshold` thick; red where it is thinnest, through orange to yellow
// near `threshold`.
fn thin_wall_color(thickness: f32, threshold: f32, base: vec4<f32>) -> vec4<f32> {
    if (thickness >= threshold) {
        return base;
    }
    let h = clamp(thickness / threshold, 0.0, 1.0);
    return vec4<f32>(1.0, 0.85 * h, 0.0, 1.0);
}

// The inside length, in voxels, at which the sign view is two thirds of the way to its
// thick colour. Kept in step with `SIGN_SCALE_VOXELS`, and the colours with `SIGN_*_COLOR`,
// in Rust.
const SIGN_SCALE_VOXELS: f32 = 16.0;
const SIGN_THIN_COLOR: vec3<f32> = vec3<f32>(0.02, 0.06, 0.25);
const SIGN_THICK_COLOR: vec3<f32> = vec3<f32>(0.85, 0.95, 1.0);
const SIGN_EDGE_COLOR: vec3<f32> = vec3<f32>(1.0, 0.1, 0.05);

// The sign view's colour for a ray `voxels` long inside the solid, in linear light: light
// falls off through the solid as through tinted glass, from the thin colour to the thick.
// Red if the ray met the inside where it entered or left the grid, a sign error.
fn sign_color(voxels: f32, inside_at_edge: bool) -> vec4<f32> {
    if (inside_at_edge) {
        return vec4<f32>(SIGN_EDGE_COLOR, 1.0);
    }
    let h = 1.0 - exp(-voxels / SIGN_SCALE_VOXELS);
    return vec4<f32>(mix(SIGN_THIN_COLOR, SIGN_THICK_COLOR, h), 1.0);
}
