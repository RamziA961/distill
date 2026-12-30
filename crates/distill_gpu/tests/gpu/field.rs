//! Tests what is measured or read from a field that is already on the GPU.

mod bands;
mod extent;
mod faces;
mod readback;
mod reads;
mod steepness;

/// Leaves a wall of `thickness` below the surface.
const SHELL: &str = "override thickness: f32;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }";
