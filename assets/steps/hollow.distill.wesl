// Hollows the model, leaving a wall just inside its surface.
//
// Add it after steps that cut or join shapes, so that the wall follows them, and before a drain
// hole. After a twist or another step that distorts the model, add True distances first, or the
// wall comes out uneven.

import distill::sdf::shell;

// The thickness of the wall, in model units.
@starts_at(0.02 * size)
@min(0.0)
override thickness: f32 = 0.05;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return shell(d, thickness);
}
