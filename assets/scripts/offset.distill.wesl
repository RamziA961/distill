// Grows the shape outward by `amount` model units, or shrinks it if negative.
//
// Exact only while the input is a true distance; after scripts that bend the field, the
// offset is uneven.

override amount: f32 = 0.05;
// How far the surface moves out, so the grid leaves room for it.
override reach: f32 = amount;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amount;
}
