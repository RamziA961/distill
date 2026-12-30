// Adds curved horns, a few units away from the origin. It stands for the long steps that people
// write, so that a test can put one in front of another shape.

import distill::sdf::op_union;

// A horn that bends from `a`, towards `b`, to `c`, and gets thinner on the way.
fn horn(q: vec3<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
    var best = 1e6;
    var before = a;
    for (var i = 1; i <= 16; i++) {
        let t = f32(i) / 16.0;
        let next = mix(mix(a, b, t), mix(b, c, t), t);
        let side = next - before;
        let h = clamp(dot(q.xy - before, side) / dot(side, side), 0.0, 1.0);
        let radius = mix(0.2, 0.02, pow((f32(i) - 1.0 + h) / 16.0, 1.15));
        best = min(best, length(vec3<f32>(q.xy - before - side * h, q.z * 1.1)) - radius);
        before = next;
    }
    return best / 1.1;
}

fn hand(q: vec3<f32>) -> f32 {
    let one = horn(q, vec2<f32>(5.0, 5.0), vec2<f32>(6.0, 7.0), vec2<f32>(4.0, 8.0));
    let two = horn(q, vec2<f32>(5.5, 4.0), vec2<f32>(6.5, 4.1), vec2<f32>(7.0, 5.0));
    let three = horn(q, vec2<f32>(4.0, 3.0), vec2<f32>(5.0, 2.8), vec2<f32>(5.5, 3.5));
    return min(one, min(two, three));
}

// `p` turned about y, with both halves of x alike, so that one horn is drawn on each side.
fn turned(p: vec3<f32>, by: f32) -> vec3<f32> {
    let q = vec3<f32>(abs(p.x), p.yz);
    return vec3<f32>(q.x * sin(by) + q.z * cos(by), q.y, q.x * cos(by) - q.z * sin(by));
}

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return op_union(d, min(hand(turned(p, 1.0)), hand(turned(p, 2.4))));
}
