import distill::sdf::{op_smooth_union, op_smooth_intersection};

// How many blades there are.
@min(2.0) @max(16.0) @nudge(1.0)
override blades: f32 = 6.0;
// Where the first blade is, in blades. Half a blade is between two of the full blades.
@nudge(0.05)
override offset: f32 = 0.5;
// Where the blades begin along the passage: 0 is the inlet at the top, and 1 the outlet.
@min(0.0) @max(0.9) @nudge(0.05)
override start: f32 = 0.38;
// How far a blade winds around the axis from inlet to outlet, in degrees.
@nudge(1.0)
override wrap: f32 = 60.0;
// How steeply it winds where it scoops up the air, and where it throws it out, in degrees for the
// length of the passage.
@nudge(1.0)
override scoop: f32 = 110.0;
@nudge(1.0)
override sweep: f32 = 70.0;
// The thickness of a blade at its free edge and at the hub.
@min(0.2) @nudge(0.1)
override tip: f32 = 1.4;
@min(0.2) @nudge(0.1)
override root: f32 = 3.0;
// How far the corner between a blade and the hub is rounded.
@min(0.0) @nudge(0.1)
override fillet: f32 = 3.0;

const PI: f32 = 3.14159265;
// The passage, the same as in the hub: its middle, and how far the hub is from it. The free edges
// of the blades are on a smaller ellipse around the same middle.
const MIDDLE: vec2<f32> = vec2<f32>(55.0, 22.0);
const HUB: vec2<f32> = vec2<f32>(43.0, 36.0);
const EDGE: vec2<f32> = vec2<f32>(23.0, 28.0);

// The distance to an ellipse around the middle, negative inside.
fn ellipse(q: vec2<f32>, radii: vec2<f32>) -> f32 {
    let k = length(q / radii);
    return k * (k - 1.0) / length(q / (radii * radii));
}

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let r = length(p.xz);
    let q = max(MIDDLE - vec2<f32>(r, p.y), vec2<f32>(0.001));

    // How far along the passage `p` is, and how much that changes for each unit of length.
    let scale = 0.5 * (HUB + EDGE);
    let u = q / scale;
    let t = atan2(u.y, u.x) * 2.0 / PI;
    let rate = length(u.yx / scale) / dot(u, u) * 2.0 / PI;

    // The angle of the blade there, on a smooth curve with the given slopes at its ends, and how
    // much that changes.
    let slopes = vec3<f32>(scoop, sweep, wrap);
    let curve = vec3<f32>(t * (1.0 - t) * (1.0 - t), t * t * (t - 1.0), t * t * (3.0 - 2.0 * t));
    let change = vec3<f32>((1.0 - t) * (1.0 - 3.0 * t), t * (3.0 * t - 2.0), 6.0 * t * (1.0 - t));
    let turn = radians(dot(slopes, curve));
    let winding = radians(dot(slopes, change)) * rate;

    // How far `p` is from the nearest blade, straight through it rather than around the axis.
    let step = 2.0 * PI / blades;
    let a = atan2(p.z, p.x) - turn - offset * step;
    let around = r * (a - step * round(a / step));
    let across = abs(around) / sqrt(1.0 + r * r * winding * winding);

    // A blade is thickest at the hub, and gets thin towards its front.
    let height = max(-ellipse(q, HUB), 0.0);
    let behind = (t - start) / rate;
    let thickness = mix(root, tip, smoothstep(0.0, 14.0, height));
    var blade = across - 0.5 * thickness * smoothstep(-2.0, 7.0, behind);

    // It ends at the free edge and at the front. It reaches into the hub, and past the size to
    // which a later step cuts the wheel.
    blade = op_smooth_intersection(blade, -ellipse(q, EDGE), 0.4);
    blade = op_smooth_intersection(blade, -behind, 1.0);
    blade = max(blade, max(r - 53.0, max(-16.0 - p.y, 8.0 - r)));
    return op_smooth_union(d, blade, fillet);
}
