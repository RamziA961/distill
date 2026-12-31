import distill::sdf::{op_union, op_smooth_intersection};
import object::passage::hub_side;
import object::wheel::{top, back, uncut};

// How far the edge of the nose is rounded.
@min(0.0) @nudge(0.5)
override nose: f32 = 5.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let side = max(hub_side(p), back - p.y);
    let hub = max(op_smooth_intersection(side, p.y - top, nose), length(p.xz) - uncut);
    return op_union(d, hub);
}
