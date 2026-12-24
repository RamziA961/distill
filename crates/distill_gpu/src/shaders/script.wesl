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
// elsewhere the field is its cell's corners interpolated, a few voxels off at worst, and
// where its surface reaches a cell its corners showed far, that cell is given a brick too.
// Its input holds exact values at the depths the step reads where that matters: see
// below. It reads one field and writes another, so the result never depends
// on the order points run in.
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
// A step says nothing of how far it reads or moves the surface: both are measured. Before
// the steps run, a rough look runs them at the corners of cells over the largest box the
// grid may take, and sees at which depths of its input each reads where its result
// depends on what it read, and where the result goes. Each field then holds exact values
// about its surface and at the depths the step after it reads, the voxelized mesh too,
// and the grid leaves room for the result. A value that matters only by a hair, such as
// `d` where a far shape is the surface of `min(d, shape)`, does not count. As a step runs, each
// value it reads outside its input's exact values, where its result must be exact, is
// checked: if nudging it by as much as interpolating it can be off moves the result, the
// input holds it next time, and the steps run again. A result that runs on for ever, such
// as a ground plane, is cut off at the grid's edge: bound it with a box.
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
    BRICK, Band, Counter, READ_BINS, SIDE, atlas_origin, cell_at, cells_of, corner_index_of,
    corner_voxel_of, field_at, field_held_at, within,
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

// The depths the output holds its values in bricks at, in voxels: those the step after it
// reads.
@group(3) @binding(1)
var<uniform> band: Band;

// The depths the input holds its values in bricks at, in voxels.
@group(3) @binding(2)
var<uniform> input_band: Band;

// How far each value read outside the input's bricks is nudged, up and down, to see
// whether the result depends on it, in model units: as far as interpolating it from its
// cell's corners can be off on the grid the step runs on.
@group(3) @binding(3)
var<uniform> read_nudge: f32;

// What the script has read of its input at the point it runs at, through `note_read`:
// how many values it read outside the input's bricks, the first `NOTED_READS` of them as
// read, and the nearest and furthest inside and outside the input's surface of those its
// result depends on, in model units (see `depends_on_read`).
var<private> unheld_reads: u32;
var<private> noted_reads: array<f32, NOTED_READS>;
// How its result moves with each of them: 1 with it, -1 against it, 0 not at all.
var<private> noted_moves: array<i32, NOTED_READS>;
var<private> nearest_inside: f32;
var<private> furthest_inside: f32;
var<private> nearest_outside: f32;
var<private> furthest_outside: f32;
// How far values read are nudged, 0 while they are noted rather than nudged, and which of
// them: its index among those read outside the input's bricks, or `ALL_READS`.
var<private> nudge_amount: f32;
var<private> nudged_read: u32;
// Whether values read from the input's bricks count too, as in a rough look, whose input
// has none.
var<private> count_held_reads: bool;

// Values read at a point that are each nudged on their own to see whether the result
// depends on them; past these, only all of them together are.
const NOTED_READS: u32 = 16u;

// Further than any value read: the nearest of none.
const NO_READ: f32 = 3.4e38;

// Stands for every value read, in `nudge`.
const ALL_READS: u32 = 0xffffffffu;

// How deep a bin of its result's depth a rough look tells apart is, in nudges: a few voxels
// more than a cell of the grid the step runs on, so its corners fall in each.
const BIN_NUDGES: f32 = 4.0;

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

    var held = true;
    let c000 = field_held_at(vec3<u32>(i0.x, i0.y, i0.z), &held);
    let c100 = field_held_at(vec3<u32>(i1.x, i0.y, i0.z), &held);
    let c010 = field_held_at(vec3<u32>(i0.x, i1.y, i0.z), &held);
    let c110 = field_held_at(vec3<u32>(i1.x, i1.y, i0.z), &held);
    let c001 = field_held_at(vec3<u32>(i0.x, i0.y, i1.z), &held);
    let c101 = field_held_at(vec3<u32>(i1.x, i0.y, i1.z), &held);
    let c011 = field_held_at(vec3<u32>(i0.x, i1.y, i1.z), &held);
    let c111 = field_held_at(vec3<u32>(i1.x, i1.y, i1.z), &held);

    let x00 = mix(c000, c100, f.x);
    let x10 = mix(c010, c110, f.x);
    let x01 = mix(c001, c101, f.x);
    let x11 = mix(c011, c111, f.x);
    return note_read(mix(mix(x00, x10, f.y), mix(x01, x11, f.y), f.z) * grid.voxel_size, held);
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
    return field_at(id) * grid.voxel_size;
}

// The input field at voxel `id`'s centre, in model units, as the script reads it for `d`:
// through `note_read`.
fn input_as_read(id: vec3<u32>) -> f32 {
    var held = true;
    let value = field_held_at(id, &held) * grid.voxel_size;
    return note_read(value, held);
}

// `value`, read from the input, `held` in a brick or else its cell's corners interpolated.
// One not held, or any in a rough look, is counted and noted, or nudged as `nudge` asked.
fn note_read(value: f32, held: bool) -> f32 {
    if (held && !count_held_reads) {
        return value;
    }
    let index = unheld_reads;
    unheld_reads += 1u;
    if (nudge_amount != 0.0) {
        let nudged = nudged_read == ALL_READS || nudged_read == index;
        return value + select(0.0, nudge_amount, nudged);
    }
    if (index < NOTED_READS) {
        noted_reads[index] = value;
    }
    return value;
}

// Starts noting what the script reads at a point; with `count_held`, values read from the
// input's bricks count too.
fn begin_reads(count_held: bool) {
    unheld_reads = 0u;
    nearest_inside = NO_READ;
    furthest_inside = 0.0;
    nearest_outside = NO_READ;
    furthest_outside = 0.0;
    nudge_amount = 0.0;
    noted_moves = array<i32, NOTED_READS>();
    count_held_reads = count_held;
}

// How many of the values read outside the input's bricks were noted, each to be nudged on
// its own.
fn noted_read_count() -> u32 {
    return min(unheld_reads, NOTED_READS);
}

// Nudges the `index`th value read outside the input's bricks, and no other, or all of them
// for `ALL_READS`, by `read_nudge`, up or down, from the next time the script runs.
fn nudge(index: u32, up: bool) {
    nudge_amount = select(-read_nudge, read_nudge, up);
    nudged_read = index;
    unheld_reads = 0u;
}

// Which way `nudged`, the script's result with values it read nudged, lies from `value`,
// its result as read: 1 above, -1 below, or 0 if within a quarter of a voxel.
fn result_moved(value: f32, nudged: f32) -> i32 {
    if (abs(nudged - value) > 0.25 * grid.voxel_size) {
        return select(-1, 1, nudged > value);
    }
    return i32(is_number(nudged) != is_number(value));
}

// Counts the `index`th noted value among those the result depends on, moving as `moves`
// says: 1 with it, -1 against it.
fn depends_on_read(index: u32, moves: i32) {
    let value = noted_reads[index];
    noted_moves[index] = moves;
    if (value < 0.0) {
        nearest_inside = min(nearest_inside, -value);
        furthest_inside = max(furthest_inside, -value);
    } else {
        nearest_outside = min(nearest_outside, value);
        furthest_outside = max(furthest_outside, value);
    }
}

// Counts the first `count` noted values among those the result depends on, together.
fn depends_on_reads(count: u32, moves: i32) {
    for (var index = 0u; index < count; index++) {
        depends_on_read(index, moves);
    }
}

// Whether `value`, the script's result at a voxel of a brick, read values outside the
// input's bricks there and lies within the output's band, where it must be exact: then
// whether those values matter is checked by nudging them.
fn reads_need_checking(value: f32) -> bool {
    return unheld_reads > 0u && within(value / grid.voxel_size, band);
}

const INFINITY_BITS: u32 = 0x7f800000u;

// Reports how near and how far from the input's surface the values the result depends on
// lay, of those read outside the input's bricks at a voxel within the output's band, in
// model units: the input must hold values in bricks from the nearest of them to the
// furthest, on each side, which the run reads back and runs again for.
fn report_run_reads() {
    if (nearest_inside < NO_READ) {
        atomicMax(&output_counter.read_inside, bitcast<u32>(furthest_inside));
        atomicMax(&output_counter.nearest_inside, INFINITY_BITS - bitcast<u32>(nearest_inside));
    }
    if (nearest_outside < NO_READ) {
        atomicMax(&output_counter.read_outside, bitcast<u32>(furthest_outside));
        atomicMax(&output_counter.nearest_outside, INFINITY_BITS - bitcast<u32>(nearest_outside));
    }
}

// Reports what a rough look read at a corner, where its result is `value`: how deep the
// values its result depends on lay, against how deep the result is.
fn report_look_reads(value: f32) {
    if (!is_number(value)) {
        return;
    }
    for (var index = 0u; index < noted_read_count(); index++) {
        if (noted_moves[index] != 0) {
            report_shift(value, noted_reads[index], noted_moves[index] > 0);
        }
    }
}

// Leaves in the output's counter that a result of `value` depends on a value `read`, and
// moves with it if `rising`, or against it. A step that moves the surface by what it reads
// reads at its result's depth and a shift, the same however deep that is, `read - value`;
// one that turns the field inside out, as a shell's inner wall, at that depth's other side
// and a shift, `read + value`. The least and the greatest shift of either kind are kept
// for each bin of the result's depth, so what a step reads at one depth, as where it blends
// two shapes, says nothing of the others. Exact for an offset or a shell; for a step that
// makes the field steeper or shallower they vary within a bin. The run's check finds what
// corners miss.
//
// Shifts are kept as fixed-point numbers of bins above 0, which stands for none, and the
// least as how far it is below the most there can be.
fn report_shift(value: f32, read: f32, rising: bool) {
    let width = BIN_NUDGES * read_nudge;
    let bins = f32(READ_BINS);
    let bin = u32(clamp(floor(value / width) + 0.5 * bins, 0.0, bins - 1.0));
    let shift = clamp((read - select(-value, value, rising)) / width, -8192.0, 8192.0);
    let word = u32(i32(round(shift * 65536.0)) + (1 << 30u));
    let index = 2u * (bin + select(READ_BINS, 0u, rising));
    atomicMax(&output_counter.read_width, bitcast<u32>(width));
    atomicMax(&output_counter.read_shifts[index], word);
    atomicMax(&output_counter.read_shifts[index + 1u], (1u << 31u) - word);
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
