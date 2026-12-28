// Twists the model around an upright line, while its bottom stays where it is.
//
// Twisting distorts the distances, so add True distances after this step, before Hollow or any
// other step that measures from the surface.

import distill::script::sample_sdf;
import distill::space::twist;

// How far the top is turned, in radians. 1.57 is a quarter turn. The turn is counterclockwise
// seen from above, or clockwise if the value is negative.
@nudge(0.087266)
override turn: f32 = 1.5708;
// Where the twist starts on y.
@unit(model)
@starts_at(bottom)
override bottom: f32 = -1.0;
// The height above that at which the model has made the whole turn. Past it, the model keeps
// turning.
@unit(model)
@starts_at(height)
@min(0.01 * height)
override height: f32 = 2.0;
// The line that the model is twisted around.
@unit(model)
@starts_at(centre_x)
override centre_x: f32 = 0.0;
@unit(model)
@starts_at(centre_z)
override centre_z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let start = vec3<f32>(centre_x, bottom, centre_z);
    return sample_sdf(twist(p - start, turn / height) + start);
}
