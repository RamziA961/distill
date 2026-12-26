// Bends the model into an arc, as a straight bar into a bow or a ring.
//
// Along the line through the middle it keeps its length: past that, its outside stretches and
// its inside is squeezed. That distorts the distances: add True distances after it, before a
// Hollow or anything else that measures from the surface.

import distill::script::sample_sdf;
import distill::space::bend;

// Which way the line that bends runs. Its ends go up, +y, or for Y to the front, +z.
@choices(X, Y, Z)
override along: u32 = 0u;
// How far one end is turned from the other, in radians: 1.57 is a quarter turn, and 6.28 a
// ring. Negative bends it the other way.
// It is dragged by 5 degrees.
@nudge(0.087266)
override turn: f32 = 1.5708;
// How long the part is that takes that turn, in model units. It goes on bending past it.
@starts_at(size)
@min(0.01 * size)
override span: f32 = 2.0;
// The middle of the bend, which stays where it is, in model units.
@starts_at(centre_x)
override x: f32 = 0.0;
@starts_at(centre_y)
override y: f32 = 0.0;
@starts_at(centre_z)
override z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let middle = vec3<f32>(x, y, z);
    let q = p - middle;
    let rate = turn / span;
    // `bend` bends what runs along x towards y: swap the axes round it for the others.
    if along == 1u {
        return sample_sdf(middle + bend(q.yzx, rate).zxy);
    } else if along == 2u {
        return sample_sdf(middle + bend(q.zyx, rate).zyx);
    }
    return sample_sdf(middle + bend(q, rate));
}
