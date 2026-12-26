// Twists the model about an upright line, its bottom staying where it is.
//
// Twisting distorts the distances: add True distances after it, before a Hollow or anything
// else that measures from the surface.

import distill::script::sample_sdf;
import distill::space::twist;

// How far the top is turned, in degrees: counterclockwise from above, or clockwise if
// negative.
override turn: f32 = 90.0;
// Where the twist starts on y, in model units.
// Starts at: bottom
override bottom: f32 = -1.0;
// How far above that it has turned all the way, in model units. It goes on turning past it.
// Starts at: 100% of height
override height: f32 = 2.0;
// The line it twists about.
// Starts at: centre x
override centre_x: f32 = 0.0;
// Starts at: centre z
override centre_z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let start = vec3<f32>(centre_x, bottom, centre_z);
    return sample_sdf(twist(p - start, radians(turn) / height) + start);
}
