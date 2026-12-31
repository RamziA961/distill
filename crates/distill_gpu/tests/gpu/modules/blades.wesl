// The blades, which wind around the axis from the inlet to the outlet.

import distill::sdf::op_smooth_intersection;
import object::passage::{from_middle, hub_radii, ellipse};
import object::wheel::{back, uncut};

// How many blades there are.
@min(2.0) @max(16.0) @nudge(1.0)
override blades: f32 = 6.0;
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

const PI: f32 = 3.14159265;
// The free edges are on a smaller ellipse around the passage's middle.
const EDGE: vec2<f32> = vec2<f32>(23.0, 28.0);

// The distance to every other row of blades. `offset` turns them, in blades, and `start` is where
// they begin along the passage: 0 is the inlet at the top, and 1 the outlet.
fn row(p: vec3<f32>, offset: f32, start: f32) -> f32 {
    let r = length(p.xz);
    let q = from_middle(p);

    // How far along the passage `p` is, and how much that changes for each unit of length.
    let scale = 0.5 * (hub_radii() + EDGE);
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
    let height = max(-ellipse(q, hub_radii()), 0.0);
    let behind = (t - start) / rate;
    let thickness = mix(root, tip, smoothstep(0.0, 14.0, height));
    var blade = across - 0.5 * thickness * smoothstep(-2.0, 7.0, behind);

    // It ends at the free edge and at the front. It reaches into the hub, and past the size to
    // which a later step cuts the wheel.
    blade = op_smooth_intersection(blade, -ellipse(q, EDGE), 0.4);
    blade = op_smooth_intersection(blade, -behind, 1.0);
    return max(blade, max(r - uncut, max(back + 2.0 - p.y, 8.0 - r)));
}
