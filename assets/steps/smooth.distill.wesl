// Smooths the model. It softens sharp edges, and removes bumps and scratches finer than its
// reach.
//
// Use it on a rough scan, or where parts were joined. Thin parts get thinner, so keep the reach
// well under their thickness.

import distill::script::blur;

// How far around each point to average, in model units. A longer reach gives a smoother model.
@starts_at(0.02 * size)
@min(0.0)
override reach: f32 = 0.05;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return blur(p, reach);
}
