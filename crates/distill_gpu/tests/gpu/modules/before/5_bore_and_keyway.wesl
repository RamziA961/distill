import distill::sdf::{op_union, op_difference};

// The radius of the shaft.
@min(1.0) @nudge(0.1)
override shaft: f32 = 6.0;
// How much wider the hole is than the shaft, on each side.
@min(0.0) @nudge(0.05)
override room: f32 = 0.1;
// The width of the key, and how far its slot goes out from the shaft.
@min(0.0) @nudge(0.1)
override key_width: f32 = 4.0;
@min(0.0) @nudge(0.1)
override key_depth: f32 = 1.8;
// The width of the bevel at both ends of the hole.
@min(0.0) @nudge(0.1)
override bevel: f32 = 0.8;

// The nose and the back of the hub.
const TOP: f32 = 27.0;
const BACK: f32 = -18.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let hole = length(p.xz) - shaft - room;
    let slot = max(abs(p.x) - 0.5 * key_width - room, max(-p.z, p.z - shaft - key_depth));
    let to_end = min(TOP - p.y, p.y - BACK);
    let mouth = (hole - bevel + to_end) * 0.70710678;
    return op_difference(d, op_union(op_union(hole, slot), mouth));
}
