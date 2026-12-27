// Ripples the surface in bands across y.
//
// Moving the surface makes the field steeper than a true distance, by up to 1 + TAU * frequency
// * amplitude times, which is 1.75 for the default values. Later steps that rely on true
// distances, such as an offset or a shell, then give uneven results. Put those steps first, or
// keep that product well under 1.

// How far the surface moves in and out, in model units.
override amplitude: f32 = 0.02;
// The number of ripples for each model unit.
override frequency: f32 = 6.0;

const TAU: f32 = 6.28318530718;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amplitude * sin(TAU * frequency * p.y);
}
