// Bends the model into an arc, for example a straight bar into a bow or a ring.
//
// The line through the middle keeps its length. The outside of the bend is stretched, and the
// inside is squeezed. This distorts the distances, so add True distances after this step, before
// Hollow or any other step that measures from the surface.

import distill::script::sample_sdf;
import distill::space::bend;

// The direction of the line that bends. Its ends go up, towards +y, or for Y to the front,
// towards +z.
@choices(X, Y, Z)
override along: u32 = 0u;
// How far one end is turned compared to the other, in radians. 1.57 is a quarter turn, and 6.28
// makes a ring. A negative value bends the model the other way.
@nudge(0.087266)
override turn: f32 = 1.5708;
// The length of the part that makes this turn. Past it, the model keeps bending.
@unit(model)
@starts_at(size)
@min(0.01 * size)
override span: f32 = 2.0;
// The middle of the bend, which stays where it is.
@unit(model)
@starts_at(centre_x)
override x: f32 = 0.0;
@unit(model)
@starts_at(centre_y)
override y: f32 = 0.0;
@unit(model)
@starts_at(centre_z)
override z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let middle = vec3<f32>(x, y, z);
    let q = p - middle;
    let rate = turn / span;
    // `bend` bends what runs along x towards y, so swap the axes for the other directions.
    if along == 1u {
        return sample_sdf(middle + bend(q.yzx, rate).zxy);
    } else if along == 2u {
        return sample_sdf(middle + bend(q.zyx, rate).zyx);
    }
    return sample_sdf(middle + bend(q, rate));
}
