// Measures the distances of a field again, from the field's own surface. The step
// `distill_gpu::TrueDistances` runs this.
//
// The question for each voxel is how far it is from the nearest point of the surface. Checking
// every point of the surface for every voxel would take far too long, so this works in three
// stages:
//
// 1. **Find** points on the surface. The surface passes between two neighbouring voxels if one is
//    inside the solid and the other is outside, and their values show where between them it is.
//    Each brick keeps the points nearest the eight corners of its cell.
// 2. **Spread** them from corner to corner. Each corner of the cells asks other corners which
//    point they know, and keeps the one nearest to itself. The first rounds ask corners far away,
//    and later rounds ask closer ones, so a point can cross the whole grid in about ten rounds.
//    This is known as jump flooding. A corner can miss the very nearest point, but it ends up
//    with one close to it.
// 3. **Slide** along the surface. A voxel starts from the points that the corners of its cell
//    know, which are near the right place but not exactly there. From each, it moves along the
//    surface towards itself in a few short moves, and keeps the shortest distance that it finds.
//
// The result is accurate to a small part of a voxel on smooth surfaces. At sharp edges it can be
// off by most of a voxel, because the grid cannot hold a perfectly sharp edge.
//
// The passes, in order:
//
// 1. `find` finds the points in each brick, and `gather` gives each corner the nearest of those
//    that its cells found.
// 2. `spread` runs once for each round.
// 3. `corners` and `bricks` slide, and write the distances. They run in the same way as the
//    passes of a script.
//
// A rough look has no bricks, only corners. There, `seed` gives the corners their first points in
// place of `find` and `gather`. `rough` then uses the distance to the point that each corner
// knows in the end, without sliding.

import package::script::{
    brick_slot, brick_voxel, corner_voxel, is_brick, is_corner, write_brick, write_corner,
};
import package::sparse::{
    BRICK, Counted, EMPTY, SIDE, atlas_origin, cell_at, cell_index_of, cells_of, corner_index_of,
    field_at, field_sample,
};
import package::sparse_field::{field_pool, field_table, grid};

// A point of the surface. This is the cell that it is in, or EMPTY if there is no point, and its
// position in the cell, in the form that `pack` returns.
struct SurfacePoint {
    cell: u32,
    local: u32,
}

// The point that each corner knows. A pass reads `known`, and writes `learned` for the next
// pass.
@group(2) @binding(0)
var<storage, read> known: array<SurfacePoint>;

@group(2) @binding(1)
var<storage, read_write> learned: array<SurfacePoint>;

// For each brick, the points nearest to the eight corners of its cell, as packed positions in
// the cell.
@group(2) @binding(2)
var<storage, read_write> found: array<u32>;

// The settings of a pass. Each pass only uses those that it needs.
struct Pass {
    // How many corners away `spread` looks.
    reach: u32,
    // The first brick that `find` processes.
    first_brick: u32,
    pad_0: u32,
    pad_1: u32,
}

@group(2) @binding(3)
var<uniform> this_pass: Pass;

// The cell of each brick of the input, and the number of bricks that were asked for.
@group(2) @binding(4)
var<storage, read> brick_cells: array<u32>;

@group(2) @binding(5)
var<storage, read> input_counter: Counted;

// The number of steps along each axis of a cell to which a packed point is rounded.
const PACKED_STEPS: f32 = 1023.0;

// How many points a voxel starts from, which are the nearest that the corners of its cell know,
// and how many times it moves along the surface from each of them.
const STARTS: u32 = 3u;
const MOVES: u32 = 4u;

// The longest move along the surface, and the distance below which a slide has arrived, both in
// voxels.
const LONGEST_MOVE: f32 = 2.0;
const ARRIVED: f32 = 0.03;

// If a voxel is at most this many voxels from the surface, according to the field, it also
// starts from its own position.
const NEAR: f32 = 3.0;

// Must match the `@workgroup_size` of the passes over corners.
const CORNERS_SIZE: u32 = 4u;

// This is further away than any point can be. It means that no distance was found.
const NOWHERE: f32 = 1e9;

// Packs `local` into 30 bits. This is a position in a cell, in voxels from the cell's first
// voxel.
fn pack(local: vec3<f32>) -> u32 {
    let steps = vec3<u32>(round(local / f32(BRICK) * PACKED_STEPS));
    return steps.x | (steps.y << 10u) | (steps.z << 20u);
}

// The position of `point`, in voxels from the first voxel of the grid.
fn place(point: SurfacePoint) -> vec3<f32> {
    let steps = (vec3<u32>(point.local) >> vec3<u32>(0u, 10u, 20u)) & vec3<u32>(1023u);
    let cell = cell_at(point.cell, cells_of(grid.resolution));
    return vec3<f32>(cell * BRICK) + vec3<f32>(steps) * f32(BRICK) / PACKED_STEPS;
}

// The position of the corner number `index` of a cell, out of eight. x changes fastest.
fn corner_step(index: u32) -> vec3<u32> {
    return vec3<u32>(index & 1u, (index >> 1u) & 1u, (index >> 2u) & 1u);
}

// The point at the position `at`, in voxels from the first voxel of the grid. This is the
// reverse of `place`.
fn point_at(at: vec3<f32>) -> SurfacePoint {
    let n = cells_of(grid.resolution);
    let cell = vec3<u32>(clamp(floor(at / f32(BRICK)), vec3<f32>(0.0), vec3<f32>(n - 1u)));
    let local = clamp(at - vec3<f32>(cell * BRICK), vec3<f32>(0.0), vec3<f32>(f32(BRICK)));
    return SurfacePoint(cell_index_of(cell, n), pack(local));
}

// A point, and its distance in voxels.
struct Nearest {
    point: SurfacePoint,
    away: f32,
}

// Returns `point` if it is nearer to `at` than `best`, and `best` otherwise. `at` is in voxels
// from the first voxel of the grid.
fn nearer(best: Nearest, point: SurfacePoint, at: vec3<f32>) -> Nearest {
    if (point.cell == EMPTY) {
        return best;
    }
    let away = distance(at, place(point));
    if (away < best.away) {
        return Nearest(point, away);
    }
    return best;
}

// The position next to `id` in the direction `index`, out of six. If that would be below 0 or
// above `last`, this is `id` itself.
fn neighbour(id: vec3<u32>, index: u32, last: vec3<u32>) -> vec3<u32> {
    let axis = index / 2u;
    var next = id;
    if (index % 2u == 0u) {
        next[axis] = max(id[axis], 1u) - 1u;
    } else {
        next[axis] = min(id[axis] + 1u, last[axis]);
    }
    return next;
}

// Gives each corner that is within a cell of the surface an estimate of the nearest point on it.
// This is for a field that is only stored at corners.
//
// The estimate is where the field would reach zero if it kept changing as fast as it does
// towards the neighbours with the largest difference. This also finds a part that is thinner
// than a cell. No corner is inside such a part, but the field around it still changes as fast.
@compute @workgroup_size(4, 4, 4)
fn seed(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!is_corner(corner)) {
        return;
    }
    let n = cells_of(grid.resolution);
    let id = corner_voxel(corner);
    let value = field_at(id);
    var slope = vec3<f32>(0.0);
    for (var index = 0u; index < 6u; index++) {
        let axis = index / 2u;
        let there = corner_voxel(neighbour(corner, index, n));
        if (there[axis] == id[axis]) {
            continue;
        }
        let change = (field_at(there) - value) / (f32(there[axis]) - f32(id[axis]));
        if (abs(change) > abs(slope[axis])) {
            slope[axis] = change;
        }
    }
    var point = SurfacePoint(EMPTY, 0u);
    // Do not do this where the field is flat, because that says nothing about a surface.
    if (abs(value) < f32(BRICK) * length(slope)) {
        point = point_at(vec3<f32>(id) - slope * value / dot(slope, slope));
    }
    learned[corner_index_of(corner, n)] = point;
}

// Which voxels are inside the solid, for the brick that `find` is processing, with 1 bit for
// each voxel. There are 9 by 9 rows of 9 voxels along x, because a brick also stores the first
// voxels of the next cells.
var<private> inside_rows: array<u32, 81>;

// Finds the points of the surface that are nearest to each corner of a brick's cell. The
// candidates are the places where the field changes sign between two neighbouring voxels.
//
// The surface only passes between a few of the voxels, so this compares whole rows of them at
// once. If several points are equally near to a corner, the first one is kept. The order in
// which they are found therefore matters: x changes fastest, then y, then z.
@compute @workgroup_size(64)
fn find(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = this_pass.first_brick + id.x;
    // The counter includes bricks that did not fit in the pool, which do not exist.
    if (slot >= min(input_counter.count, arrayLength(&found) / 8u)) {
        return;
    }
    let cell = cell_at(brick_cells[slot], cells_of(grid.resolution));
    let origin = atlas_origin(slot, textureDimensions(field_pool).xy / SIDE);
    // Beyond the far faces of the grid, a brick only repeats its last voxels.
    let last = min(vec3<u32>(BRICK), grid.resolution - 1u - cell * BRICK);
    for (var z = 0u; z <= last.z; z++) {
        for (var y = 0u; y <= last.y; y++) {
            var row = 0u;
            for (var x = 0u; x <= last.x; x++) {
                let value = textureLoad(field_pool, origin + vec3<u32>(x, y, z), 0).x;
                row |= select(0u, 1u << x, value < 0.0);
            }
            inside_rows[y + z * SIDE] = row;
        }
    }
    var nearest: array<f32, 8>;
    var points: array<u32, 8>;
    for (var corner = 0u; corner < 8u; corner++) {
        nearest[corner] = NOWHERE;
        points[corner] = EMPTY;
    }
    for (var z = 0u; z <= last.z; z++) {
        for (var y = 0u; y <= last.y; y++) {
            let row = inside_rows[y + z * SIDE];
            // For each axis, the voxels that have the surface between them and the next voxel.
            var changes = vec3<u32>(0u);
            changes.x = (row ^ (row >> 1u)) & ((1u << last.x) - 1u);
            if (y < last.y) {
                changes.y = row ^ inside_rows[y + 1u + z * SIDE];
            }
            if (z < last.z) {
                changes.z = row ^ inside_rows[y + (z + 1u) * SIDE];
            }
            var left = changes.x | changes.y | changes.z;
            while (left != 0u) {
                let voxel = vec3<u32>(firstTrailingBit(left), y, z);
                left &= left - 1u;
                let value = textureLoad(field_pool, origin + voxel, 0).x;
                for (var axis = 0u; axis < 3u; axis++) {
                    if (((changes[axis] >> voxel.x) & 1u) == 0u) {
                        continue;
                    }
                    var next = voxel;
                    next[axis] += 1u;
                    let beyond = textureLoad(field_pool, origin + next, 0).x;
                    var point = vec3<f32>(voxel);
                    point[axis] += value / (value - beyond);
                    let packed = pack(point);
                    for (var corner = 0u; corner < 8u; corner++) {
                        let away = distance(point, vec3<f32>(corner_step(corner) * BRICK));
                        if (away < nearest[corner]) {
                            nearest[corner] = away;
                            points[corner] = packed;
                        }
                    }
                }
            }
        }
    }
    for (var corner = 0u; corner < 8u; corner++) {
        found[slot * 8u + corner] = points[corner];
    }
}

// Gives each corner the nearest point that the cells around it have found.
@compute @workgroup_size(4, 4, 4)
fn gather(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!is_corner(corner)) {
        return;
    }
    let n = cells_of(grid.resolution);
    let at = vec3<f32>(corner * BRICK);
    var best = Nearest(SurfacePoint(EMPTY, 0u), NOWHERE);
    for (var index = 0u; index < 8u; index++) {
        // This is the cell for which this corner has the number `index`.
        let step = corner_step(index);
        if (any(corner < step) || any(corner - step >= n)) {
            continue;
        }
        let cell = cell_index_of(corner - step, n);
        let slot = field_table[cell];
        if (slot == EMPTY) {
            continue;
        }
        let local = found[slot * 8u + index];
        if (local != EMPTY) {
            best = nearer(best, SurfacePoint(cell, local), at);
        }
    }
    learned[corner_index_of(corner, n)] = best.point;
}

// Gives each corner the nearest of the points that are known by the corner itself and by the
// corners that are `reach` away from it.
@compute @workgroup_size(4, 4, 4)
fn spread(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!is_corner(corner)) {
        return;
    }
    let n = cells_of(grid.resolution);
    let at = vec3<f32>(corner * BRICK);
    var best = Nearest(SurfacePoint(EMPTY, 0u), NOWHERE);
    for (var i = 0u; i < 27u; i++) {
        let step = vec3<i32>(vec3<u32>(i % 3u, (i / 3u) % 3u, i / 9u)) - 1;
        let other = vec3<i32>(corner) + step * i32(this_pass.reach);
        if (any(other < vec3<i32>(0)) || any(other > vec3<i32>(n))) {
            continue;
        }
        best = nearer(best, known[corner_index_of(vec3<u32>(other), n)], at);
    }
    learned[corner_index_of(corner, n)] = best.point;
}

// The offsets of four samples around a position. The differences between the samples give the
// slope of the field there.
const TETRAHEDRON = array<vec3<f32>, 4>(
    vec3<f32>(0.5, -0.5, -0.5),
    vec3<f32>(-0.5, -0.5, 0.5),
    vec3<f32>(-0.5, 0.5, -0.5),
    vec3<f32>(0.5, 0.5, 0.5),
);

// The result of one move of a slide. A slide looks for the point of the surface nearest to a
// voxel, by moving onto the surface and along it at the same time.
struct Slide {
    // Where to go next, and whether the position before the move was already the nearest point.
    at: vec3<f32>,
    arrived: bool,
    // These describe the position before the move: whether the surface passes between the four
    // samples, how far away the surface is according to the field, and the largest distance that
    // the surface can have from the voxel.
    passes: bool,
    off: f32,
    away: f32,
}

// Moves from `at` towards the point of the surface that is nearest to `voxel`.
fn slide_on(voxel: vec3<f32>, at: vec3<f32>) -> Slide {
    // Compute the value and the slope of the field here.
    let a = field_sample(at + TETRAHEDRON[0]);
    let b = field_sample(at + TETRAHEDRON[1]);
    let c = field_sample(at + TETRAHEDRON[2]);
    let d = field_sample(at + TETRAHEDRON[3]);
    let slope =
        TETRAHEDRON[0] * a + TETRAHEDRON[1] * b + TETRAHEDRON[2] * c + TETRAHEDRON[3] * d;
    let steepness = max(length(slope), 1e-3);
    let normal = slope / steepness;
    let off = field_sample(at) / steepness;
    let passes = min(min(a, b), min(c, d)) < 0.0 && max(max(a, b), max(c, d)) > 0.0;
    let away = voxel - at;
    var along = away - normal * dot(away, normal);
    let length_along = length(along);
    let arrived = length_along < ARRIVED && abs(off) < ARRIVED;
    along *= min(1.0, LONGEST_MOVE / max(length_along, 1e-6));
    let next = at + along - normal * clamp(off, -1.0, 1.0);
    // The surface can be up to `off` away from this position, so add that to be safe.
    return Slide(next, arrived, passes, off, length(away) + abs(off));
}

// The distance from `voxel` to the surface, in voxels, or `least` if that is smaller. This
// slides along the surface from `start`.
//
// A position only counts if the samples show that the surface passes there, because a field can
// also be near zero where there is no surface. If `trusted` is set, the surface is known to be
// near `start`. Positions that are within a voxel of it according to the field then count too.
fn slide(voxel: vec3<f32>, start: vec3<f32>, trusted: bool, least: f32) -> f32 {
    var best = least;
    var at = start;
    for (var moved = 0u; moved <= MOVES; moved++) {
        let slide = slide_on(voxel, at);
        if (slide.passes || (trusted && abs(slide.off) < 1.0)) {
            best = min(best, slide.away);
        }
        if (slide.arrived) {
            break;
        }
        at = slide.at;
    }
    return best;
}

// What the six neighbours of a voxel say about the field there.
struct Beside {
    // The value of the field at each neighbour, in the order of `neighbour`.
    values: array<f32, 6>,
    // The shortest distance to a place where the field changes sign on the way to a neighbour,
    // in voxels, or NOWHERE if there is none. The surface definitely passes through that place.
    // A slide, on the other hand, can lose its way on a part that is only a voxel or two thick,
    // or at a sharp edge.
    crossing: f32,
    // How much the field changes over the length of a voxel.
    steepness: f32,
}

// The distance from a voxel to the place where the field changes sign on the way to a neighbour,
// in voxels, or NOWHERE if it does not change. The field is `value` at the voxel and `beyond` at
// the neighbour.
fn crossing_between(value: f32, beyond: f32) -> f32 {
    return select(NOWHERE, value / (value - beyond), (value < 0.0) != (beyond < 0.0));
}

// Looks at the neighbours of the voxel `id`, whose value is `value`.
fn beside(id: vec3<u32>, value: f32) -> Beside {
    var about: Beside;
    about.crossing = NOWHERE;
    // The largest change along each axis.
    var change = vec3<f32>(0.0);
    for (var index = 0u; index < 6u; index++) {
        let beyond = field_at(neighbour(id, index, grid.resolution - 1u));
        about.values[index] = beyond;
        change[index / 2u] = max(change[index / 2u], abs(value - beyond));
        about.crossing = min(about.crossing, crossing_between(value, beyond));
    }
    about.steepness = length(change);
    return about;
}

// The largest distance that the voxel `id` can have from the surface, in voxels. This is known
// if the field changes sign next to the voxel, according to `about`, or otherwise next to one of
// its neighbours. If it does neither, this is NOWHERE.
fn at_most(id: vec3<u32>, about: Beside) -> f32 {
    if (about.crossing < NOWHERE) {
        return about.crossing;
    }
    let last = grid.resolution - 1u;
    var most = NOWHERE;
    for (var i = 0u; i < 6u; i++) {
        let next = neighbour(id, i, last);
        // Going in one direction and then in another leads to the same voxel as the other way
        // round. Each of these voxels is therefore only read once, and compared with both of the
        // neighbours next to it.
        for (var j = i; j < 6u; j++) {
            if (j != i && j / 2u == i / 2u) {
                // This leads back to `id`.
                continue;
            }
            let beyond = field_at(neighbour(next, j, last));
            most = min(most, 1.0 + crossing_between(about.values[i], beyond));
            most = min(most, 1.0 + crossing_between(about.values[j], beyond));
        }
    }
    return min(most, NOWHERE);
}

// The nearest points to a voxel that have been found so far, nearest first, and the distance to
// each. If there are fewer points, the remaining distances are NOWHERE.
struct Starts {
    at: array<vec3<f32>, STARTS>,
    away: array<f32, STARTS>,
}

// Adds `point`, in voxels, to `starts` if it is nearer to `voxel` than one of them, and if it is
// not one of them already.
fn add_start(starts: ptr<function, Starts>, voxel: vec3<f32>, point: vec3<f32>) {
    for (var i = 0u; i < STARTS; i++) {
        if ((*starts).away[i] < NOWHERE && distance((*starts).at[i], point) < 0.1) {
            return;
        }
    }
    var at = point;
    var away = distance(voxel, point);
    for (var i = 0u; i < STARTS; i++) {
        if (away < (*starts).away[i]) {
            let at_before = (*starts).at[i];
            let away_before = (*starts).away[i];
            (*starts).at[i] = at;
            (*starts).away[i] = away;
            at = at_before;
            away = away_before;
        }
    }
}

// The points nearest to `voxel` among those that the corners of `cell` know.
fn starts_about(voxel: vec3<f32>, cell: vec3<u32>) -> Starts {
    let n = cells_of(grid.resolution);
    var starts: Starts;
    for (var i = 0u; i < STARTS; i++) {
        starts.away[i] = NOWHERE;
    }
    for (var corner = 0u; corner < 8u; corner++) {
        let point = known[corner_index_of(cell + corner_step(corner), n)];
        if (point.cell != EMPTY) {
            add_start(&starts, voxel, place(point));
        }
    }
    return starts;
}

// The distance from the voxel `id`, which is in `cell`, to the surface, in model units. It is
// negative inside. `d` is the value of the field at the voxel. If the field has no surface, this
// returns `d`.
fn true_distance(id: vec3<u32>, cell: vec3<u32>, d: f32) -> f32 {
    let voxel = vec3<f32>(id);
    // Start from the points that the corners of the cell know.
    var starts = starts_about(voxel, cell);
    if (starts.away[0] >= NOWHERE) {
        return d;
    }
    var least = NOWHERE;
    let value = d / grid.voxel_size;
    let about = beside(id, value);
    // Compare the value with how fast the field changes here, because the field may be much too
    // steep or too shallow.
    if (abs(value) < NEAR * about.steepness) {
        least = at_most(id, about);
        // At a sharp edge or tip, the surface can pass between the samples with which a slide
        // looks for it, so trust the field if the surface is known to be close. If it is not,
        // the field only comes near zero here.
        let trusted = least < NOWHERE || starts.away[0] < f32(BRICK);
        least = slide(voxel, voxel, trusted, least);
    }
    for (var i = 0u; i < STARTS; i++) {
        if (starts.away[i] < NOWHERE) {
            least = slide(voxel, starts.at[i], false, least);
        }
    }
    // The points themselves are on the surface, except for the rounding when they were packed.
    least = min(least, starts.away[0]) * grid.voxel_size;
    return select(least, -least, d < 0.0);
}

@compute @workgroup_size(4, 4, 4)
fn corners(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!is_corner(corner)) {
        return;
    }
    let id = corner_voxel(corner);
    let d = field_at(id) * grid.voxel_size;
    let cell = min(corner, cells_of(grid.resolution) - 1u);
    write_corner(corner, true_distance(id, cell, d), d);
}

// Writes each corner of a field that is only stored at corners. The result is the distance to
// the point that the corner knows.
@compute @workgroup_size(4, 4, 4)
fn rough(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!is_corner(corner)) {
        return;
    }
    let id = corner_voxel(corner);
    let d = field_at(id) * grid.voxel_size;
    let point = known[corner_index_of(corner, cells_of(grid.resolution))];
    var least = abs(d);
    if (point.cell != EMPTY) {
        least = distance(vec3<f32>(id), place(point)) * grid.voxel_size;
    }
    write_corner(corner, select(least, -least, d < 0.0), d);
}

@compute @workgroup_size(9, 9, 1)
fn bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let slot = brick_slot(group);
    if (!is_brick(slot)) {
        return;
    }
    for (var z = 0u; z < SIDE; z++) {
        let texel = vec3<u32>(local.xy, z);
        let id = brick_voxel(slot, texel);
        let cell = min(id / BRICK, cells_of(grid.resolution) - 1u);
        let d = field_at(id) * grid.voxel_size;
        write_brick(slot, texel, true_distance(id, cell, d), d);
    }
}
