// How to write a script, and what it can use: the grid, the input field anywhere, and
// smoothing it.
//
// A script is a WESL module with a function
//
//     fn sdf(p: vec3<f32>, d: f32) -> f32
//
// that returns the new field at `p`, negative inside, given the input field `d` there.
// `p` is a voxel's centre in model units, the mesh's own. The host runs it at the corners
// of every cell of 8³ voxels, then at every voxel of the cells the surface comes near;
// elsewhere the field is its cell's corners interpolated. Where it reads the input there
// without a brick, the steps before, and the voxelized mesh, are given bricks there and
// the step runs again, so the surface it makes is computed from exact values; and where
// its surface reaches a cell its corners showed far, that cell is given a brick too. It
// reads one field and writes another, so the result never depends on the order points
// run in.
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

import package::common_types::sdf_to_texel;
import package::sparse::{
    BRICK, Counter, Demand, MISSED, SIDE, atlas_origin, cell_at, cell_index_of, cells_of,
    corner_index_of, corner_voxel_of, field_at_held,
};
import package::sparse_field::grid;

// The step's output, a sparse field as `sparse.wesl` describes: its corners, then which
// cells get bricks, by `step.wesl`, then the bricks.
@group(1) @binding(0)
var<storage, read_write> output_coarse: array<f32>;

@group(1) @binding(1)
var<storage, read_write> output_table: array<u32>;

@group(1) @binding(2)
var<storage, read_write> output_brick_cells: array<u32>;

// How many cells asked for a brick, which can pass the pool's capacity, and what the step
// found.
@group(1) @binding(3)
var<storage, read_write> output_counter: Counter;

@group(1) @binding(4)
var output_pool: texture_storage_3d<r16float, write>;

// Which cells of the output the step after this one read, which get bricks.
@group(3) @binding(0)
var<storage, read_write> output_demand: Demand;

// Which cells of the input this step read, as it runs in its bricks: marked here, so the
// step before, or the voxelizer, gives them bricks.
@group(3) @binding(1)
var<storage, read_write> input_demand: Demand;

// Whether the script now runs in the output's bricks, where what it reads of the input
// decides the surface, rather than at its corners.
var<private> in_bricks: bool;

// Sets that the script now runs in the output's bricks: see `in_bricks`.
fn begin_bricks() {
    in_bricks = true;
}

// The input field at voxel `id`, in voxels. In the output's bricks, its cell is marked as
// read, and a value the input's corners give rather than a brick flags the output as
// inexact: the step before, or the voxelizer, then gives the cell a brick, and the step
// runs again.
fn input_at(id: vec3<u32>) -> f32 {
    var held = false;
    let value = field_at_held(id, &held);
    if (in_bricks) {
        let cell = cell_index_of(id / BRICK, cells_of(grid.resolution));
        atomicMax(&input_demand.marks[cell], input_demand.generation);
        if (!held) {
            atomicOr(&output_counter.flags, MISSED);
        }
    }
    return value;
}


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
    let i0 = vec3<u32>(clamp(vec3<i32>(base), vec3<i32>(0), last));
    let i1 = vec3<u32>(clamp(vec3<i32>(base) + 1, vec3<i32>(0), last));

    let c000 = input_at(vec3<u32>(i0.x, i0.y, i0.z));
    let c100 = input_at(vec3<u32>(i1.x, i0.y, i0.z));
    let c010 = input_at(vec3<u32>(i0.x, i1.y, i0.z));
    let c110 = input_at(vec3<u32>(i1.x, i1.y, i0.z));
    let c001 = input_at(vec3<u32>(i0.x, i0.y, i1.z));
    let c101 = input_at(vec3<u32>(i1.x, i0.y, i1.z));
    let c011 = input_at(vec3<u32>(i0.x, i1.y, i1.z));
    let c111 = input_at(vec3<u32>(i1.x, i1.y, i1.z));

    let x00 = mix(c000, c100, f.x);
    let x10 = mix(c010, c110, f.x);
    let x01 = mix(c001, c101, f.x);
    let x11 = mix(c011, c111, f.x);
    return mix(mix(x00, x10, f.y), mix(x01, x11, f.y), f.z) * grid.voxel_size;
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

// The input field at voxel `id`'s centre, in model units.
fn input(id: vec3<u32>) -> f32 {
    return input_at(id) * grid.voxel_size;
}

// Whether `value` is a number: not NaN. Read from its bits, as a compiler may assume that
// `value != value` is never true.
fn is_number(value: f32) -> bool {
    let bits = bitcast<u32>(value);
    return (bits & 0x7f800000u) != 0x7f800000u || (bits & 0x007fffffu) == 0u;
}

// `value`, the script's result where the input was `d`, made fit to draw and mesh: NaN
// gives way to `d`, and any value is kept within the grid's diagonal, past which no
// distance in the grid can be, so it only ever shortens one and keeps its sign.
fn kept(value: f32, d: f32) -> f32 {
    let diagonal = length(vec3<f32>(grid.resolution)) * grid.voxel_size;
    return clamp(select(d, value, is_number(value)), -diagonal, diagonal);
}

// Whether `corner` is a corner of the grid's cells; the host runs whole workgroups past
// the last.
fn is_corner(corner: vec3<u32>) -> bool {
    return all(corner <= cells_of(grid.resolution));
}

// The voxel at `corner`.
fn corner_voxel(corner: vec3<u32>) -> vec3<u32> {
    return corner_voxel_of(corner, grid.resolution);
}

// Writes `value`, the script's result at `corner` where the input was `d`, in voxels,
// rounded to a half float as a brick's values are: see `sdf_to_texel`.
fn write_corner(corner: vec3<u32>, value: f32, d: f32) {
    let index = corner_index_of(corner, cells_of(grid.resolution));
    output_coarse[index] = sdf_to_texel(kept(value, d), grid);
}

// The bricks the pool holds.
fn pool_capacity() -> u32 {
    let atlas = textureDimensions(output_pool) / SIDE;
    return atlas.x * atlas.y * atlas.z;
}

// The brick the `group`th workgroup of a dispatch over the latest round of bricks given
// runs in: see `arguments` in `step.wesl`.
fn brick_slot(group: vec3<u32>) -> u32 {
    return output_counter.first + group.x + group.y * 65535u;
}

// Whether brick `slot` was given out and fits in the pool; the host runs workgroups past
// the last.
fn is_brick(slot: u32) -> bool {
    return slot < min(atomicLoad(&output_counter.count), pool_capacity());
}

// The voxel `texel` holds in brick `slot`: past the grid's far faces, the last voxel's,
// as sampling holds it.
fn brick_voxel(slot: u32, texel: vec3<u32>) -> vec3<u32> {
    let cell = cell_at(output_brick_cells[slot], cells_of(grid.resolution));
    return min(cell * BRICK + texel, grid.resolution - 1u);
}

// Writes `value`, the script's result at `texel` of brick `slot` where the input was `d`.
fn write_brick(slot: u32, texel: vec3<u32>, value: f32, d: f32) {
    let origin = atlas_origin(slot, textureDimensions(output_pool).xy / SIDE);
    let stored = sdf_to_texel(kept(value, d), grid);
    textureStore(output_pool, origin + texel, vec4<f32>(stored, 0.0, 0.0, 0.0));
}
