// Ripples the surface in bands across y.
//
// Displacing the surface makes the field steeper than a true distance: up to
// 1 + TAU * frequency * amplitude times as steep, 1.75 at the defaults. Steps after it that
// rely on true distances, such as an offset or a shell, then come out uneven; put them
// before it, or keep that product well under 1.

// How far the surface moves in and out, in model units.
override amplitude: f32 = 0.02;
// Ripples per model unit.
override frequency: f32 = 6.0;
// The surface moves out by up to the amplitude, so the grid leaves room for it, and in as
// far, so the field before holds exact values that deep.
override reach: f32 = abs(amplitude);
override depth: f32 = abs(amplitude);

const TAU: f32 = 6.28318530718;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amplitude * sin(TAU * frequency * p.y);
}
