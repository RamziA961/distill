// Stores the distances that a step has asked for where it looks for them the next time it runs. The
// comment at the top of `asked_input.wesl` explains how a step asks.

@group(0) @binding(0)
var<uniform> count: u32;

@group(0) @binding(1)
var<storage, read> asked: array<vec4<f32>>;

@group(0) @binding(2)
var<storage, read> asked_for: array<u32>;

// The distance at each of `asked`.
@group(0) @binding(3)
var<storage, read> distances: array<f32>;

// Must be laid out as in `asked_input.wesl`.
@group(0) @binding(4)
var<storage, read_write> answers: array<vec4<u32>>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= count) {
        return;
    }
    let point = ~bitcast<vec3<u32>>(asked[id.x].xyz);
    answers[asked_for[id.x]] = vec4<u32>(point, bitcast<u32>(distances[id.x]));
}
