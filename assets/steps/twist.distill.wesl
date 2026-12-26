// Twists the model about an upright line, its bottom staying where it is.
//
// Twisting distorts the distances: add True distances after it, before a Hollow or anything
// else that measures from the surface.

import distill::script::sample_sdf;
import distill::space::twist;

// How far the top is turned, in radians: 1.57 is a quarter turn. Counterclockwise from
// above, or clockwise if negative.
// It is dragged by 5 degrees.
@nudge(0.087266)
override turn: f32 = 1.5708;
// Where the twist starts on y, in model units.
@starts_at(bottom)
override bottom: f32 = -1.0;
// How far above that it has turned all the way, in model units. It goes on turning past it.
@starts_at(height)
@min(0.01 * height)
override height: f32 = 2.0;
// The line it twists about, in model units.
@starts_at(centre_x)
override centre_x: f32 = 0.0;
@starts_at(centre_z)
override centre_z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let start = vec3<f32>(centre_x, bottom, centre_z);
    return sample_sdf(twist(p - start, turn / height) + start);
}
