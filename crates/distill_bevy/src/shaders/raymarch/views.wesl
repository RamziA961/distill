// Colours for views that show what the march did rather than the surface it found.

// Samples of the field at which the step-count view is fully red. Kept in step with
// `STEP_COUNT_SCALE` in Rust.
const STEP_COUNT_SCALE: f32 = 128.0;

// `samples` on a ramp from blue (none) through green to red (STEP_COUNT_SCALE or more), in
// linear light. Red minus blue rises steadily with the count, so it can be read back.
fn step_count_color(samples: u32) -> vec4<f32> {
    let h = clamp(f32(samples) / STEP_COUNT_SCALE, 0.0, 1.0);
    return vec4<f32>(h, 4.0 * h * (1.0 - h), 1.0 - h, 1.0);
}
