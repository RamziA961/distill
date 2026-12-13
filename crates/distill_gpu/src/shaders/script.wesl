// How to write a script, and what it can use: the grid, the input field anywhere, and
// smoothing it.
//
// A script is a WESL module with a function
//
//     fn sdf(p: vec3<f32>, d: f32) -> f32
//
// that returns the new field at `p`, negative inside, given the input field `d` there.
// `p` is the voxel's centre in model units, the mesh's own. The host runs it once per
// voxel, reading one texture and writing another, so the result never depends on the
// order voxels run in.
//
// A whole script: its parameters are `override` declarations with defaults, each set per
// step, and it imports from the library what it uses.
//
//     import distill::sdf::{plane, op_difference};
//
//     // Where the base is cut flat, on y, in model units.
//     override height: f32 = 0.0;
//
//     fn sdf(p: vec3<f32>, d: f32) -> f32 {
//         return op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), height));
//     }
//
// Give each step one job, and name it for that job: a step can then be previewed, switched
// off, moved and tuned on its own, and its errors point at it. Each step reads the field
// the step before it left, so a pipeline of small steps gives what one script doing it all
// would. A piggy bank is three steps, in this order: "flat base" cuts the base, "hollow"
// hollows with `shell`, and "coin slot" cuts a slot with `box` and `op_difference`. Order
// matters: the base is cut before hollowing so the cut face gets a wall, a closed floor;
// hollowed first, the base is left open.
//
// A step that moves the surface outward says how far, in model units, with an override
// named `reach`, worked out from its other parameters with + - * /, abs, min, max and
// clamp, so the grid leaves that much room around the mesh:
//
//     override amount: f32 = 0.05;
//     override reach: f32 = amount;
//
// Shrinking, cutting and hollowing reach nowhere and need none. A result that still comes
// near the grid's edge, as one turned or moved can, gets more room after it runs, at the
// cost of running again on a grid with larger voxels. A result that runs on for ever, such
// as a ground plane, gets none and is cut off at the grid's edge: bound it with a box.
//
// Choose sizes from the model's bounds and the grid's voxel size: a detail finer than a
// voxel is lost. `d` is a true distance only while every step before kept it one.
// Displacing the surface, by noise or waves, makes the field steeper, and functions that
// rely on true distances, such as `shell`, then come out uneven: put them first.
//
// A value that is not a number, such as from `sqrt` of a negative value or `normalize` of
// a zero vector, is replaced by `d`, and a value of any size is kept within the grid's
// diagonal, so infinity becomes a large distance with its sign.

import package::common_types::{SdfGrid, sdf_from_texel, sdf_to_texel};

@group(0) @binding(0)
var input: texture_3d<f32>;

@group(0) @binding(1)
var output: texture_storage_3d<r16float, write>;

@group(0) @binding(2)
var<uniform> grid: SdfGrid;

/// The width of one voxel, in model units.
fn voxel_size() -> f32 {
    return grid.voxel_size;
}

/// The centre of voxel `id`, in model units. Same as `SdfGrid::voxel_center`.
fn voxel_center(id: vec3<u32>) -> vec3<f32> {
    return grid.min + (vec3<f32>(id) + 0.5) * grid.voxel_size;
}

/// The input field at `p`, in model units, interpolated between voxel centres. Outside the
/// grid it holds the value of the nearest edge.
fn sample_sdf(p: vec3<f32>) -> f32 {
    let last = vec3<i32>(grid.resolution) - 1;
    let g = (p - grid.min) / grid.voxel_size - 0.5;
    let base = floor(g);
    let f = clamp(g - base, vec3<f32>(0.0), vec3<f32>(1.0));
    let i0 = clamp(vec3<i32>(base), vec3<i32>(0), last);
    let i1 = clamp(vec3<i32>(base) + 1, vec3<i32>(0), last);

    let c000 = textureLoad(input, vec3<i32>(i0.x, i0.y, i0.z), 0).r;
    let c100 = textureLoad(input, vec3<i32>(i1.x, i0.y, i0.z), 0).r;
    let c010 = textureLoad(input, vec3<i32>(i0.x, i1.y, i0.z), 0).r;
    let c110 = textureLoad(input, vec3<i32>(i1.x, i1.y, i0.z), 0).r;
    let c001 = textureLoad(input, vec3<i32>(i0.x, i0.y, i1.z), 0).r;
    let c101 = textureLoad(input, vec3<i32>(i1.x, i0.y, i1.z), 0).r;
    let c011 = textureLoad(input, vec3<i32>(i0.x, i1.y, i1.z), 0).r;
    let c111 = textureLoad(input, vec3<i32>(i1.x, i1.y, i1.z), 0).r;

    let x00 = mix(c000, c100, f.x);
    let x10 = mix(c010, c110, f.x);
    let x01 = mix(c001, c101, f.x);
    let x11 = mix(c011, c111, f.x);
    return sdf_from_texel(mix(mix(x00, x10, f.y), mix(x01, x11, f.y), f.z), grid);
}

/// The input field averaged over `p` and six points `radius` model units away along the
/// axes: smooths sharp edges and details finer than about `radius`. Over a couple of
/// voxels: `return blur(p, 2.0 * voxel_size());`
fn blur(p: vec3<f32>, radius: f32) -> f32 {
    var sum = sample_sdf(p);
    sum += sample_sdf(p + vec3<f32>(radius, 0.0, 0.0));
    sum += sample_sdf(p - vec3<f32>(radius, 0.0, 0.0));
    sum += sample_sdf(p + vec3<f32>(0.0, radius, 0.0));
    sum += sample_sdf(p - vec3<f32>(0.0, radius, 0.0));
    sum += sample_sdf(p + vec3<f32>(0.0, 0.0, radius));
    sum += sample_sdf(p - vec3<f32>(0.0, 0.0, radius));
    return sum / 7.0;
}

/// The input field at voxel `id`'s centre, in model units.
fn input_at(id: vec3<u32>) -> f32 {
    return sdf_from_texel(textureLoad(input, vec3<i32>(id), 0).r, grid);
}

// Whether `id` is a voxel of the grid; the host runs whole workgroups past its edge.
fn in_grid(id: vec3<u32>) -> bool {
    return all(id < grid.resolution);
}

// Whether `value` is a number: not NaN. Read from its bits, as a compiler may assume that
// `value != value` is never true.
fn is_number(value: f32) -> bool {
    let bits = bitcast<u32>(value);
    return (bits & 0x7f800000u) != 0x7f800000u || (bits & 0x007fffffu) == 0u;
}

// Writes `value`, the script's result at voxel `id` where the input was `d`, made fit to
// draw and mesh: NaN gives way to `d`, and any value is kept within the grid's diagonal,
// past which no distance in the grid can be, so it only ever shortens one and keeps its
// sign.
fn write_output(id: vec3<u32>, value: f32, d: f32) {
    let diagonal = length(vec3<f32>(grid.resolution)) * grid.voxel_size;
    let kept = select(d, value, is_number(value));
    let texel = sdf_to_texel(clamp(kept, -diagonal, diagonal), grid);
    textureStore(output, id, vec4<f32>(texel, 0.0, 0.0, 0.0));
}
