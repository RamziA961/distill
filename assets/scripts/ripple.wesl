// Ripples the surface in bands across y.

// How far the surface moves in and out, in model units.
override amplitude: f32 = 0.02;
// Ripples per model unit.
override frequency: f32 = 6.0;

const TAU: f32 = 6.28318530718;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amplitude * sin(TAU * frequency * p.y);
}
