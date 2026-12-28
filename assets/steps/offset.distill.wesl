// Makes the model thicker or thinner all over, by moving its surface out or in.
//
// Use it for a looser or tighter fit, or to thicken parts that are too thin to print. After a
// twist or another step that distorts the model, add True distances first, or the result comes
// out uneven.

// How far the surface moves out. A negative value moves it in.
@unit(real)
@starts_at(0.02 * size)
override distance: f32 = 0.05;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - distance;
}
