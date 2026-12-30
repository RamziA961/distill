// What a script knows of the model before it, for a step that runs at a list of points. This takes
// the place of `script_input.wesl`, and reads no grid.
//
// Instead, the step asks for each distance that it needs:
//
// 1. The script runs. Where it reads a point for the first time, that point goes on a list, and the
//    script goes on with 0 for now.
// 2. The steps before run at all the points on the list, and `answers.wesl` stores what they find.
// 3. The script runs again. It reads the same points in the same order, and now gets the answers.
//
// Where a script reads depends on what it has read before, if it follows the surface for example.
// The points after a wrong 0 are then wrong too. So an answer only counts if it is for the very
// point that was asked for, and the steps are repeated until nothing is asked any more. At least one
// more read of each script is right each time, so this comes to an end.

// How many millimetres one model unit is. It is 1 for a model that has no size.
@group(3) @binding(5)
var<uniform> model_unit: f32;

// The answers so far: a row of `reads_kept` for each point that the script runs at. The first three
// numbers are the bits of the point that was asked for, inverted. The buffer starts out as 0, and is
// then not taken for an answer at the origin. Bits are compared because NaN does not equal itself.
// They are written here, when the script asks, because the bits of NaN may change on the way through
// a list of points. The fourth number is the bits of the distance, which `answers.wesl` writes.
@group(2) @binding(0)
var<storage, read_write> answers: array<vec4<u32>>;

// The list of points to ask for, and which of `answers` each is for.
@group(2) @binding(1)
var<storage, read_write> asked: array<vec4<f32>>;
@group(2) @binding(2)
var<storage, read_write> asked_for: array<u32>;

struct Asking {
    // How many points are on the list.
    count: atomic<u32>,
    // The most that the script has read at one point. If this is more than `reads_kept`, there is no
    // room for the rest, and the step has to run with longer rows.
    most_reads: atomic<u32>,
    reads_kept: u32,
}

@group(2) @binding(3)
var<storage, read_write> asking: Asking;

// Which row of `answers` this point has, and how often the script has read so far.
var<private> row: u32;
var<private> reads: u32;

// Prepares for running the script at the point with this number in its batch.
fn begin_asking(point: u32) {
    row = point;
    reads = 0u;
}

// The input at `p`, in model units. `held` stays as it is, because a value is never interpolated.
fn read_input(p: vec3<f32>, held: ptr<function, bool>) -> f32 {
    let read = reads;
    reads++;
    if (read >= asking.reads_kept) {
        atomicMax(&asking.most_reads, reads);
        return 0.0;
    }
    let place = row * asking.reads_kept + read;
    let answer = answers[place];
    let point = ~bitcast<vec3<u32>>(p);
    if (all(answer.xyz == point)) {
        return bitcast<f32>(answer.w);
    }
    answers[place] = vec4<u32>(point, 0u);
    let next = atomicAdd(&asking.count, 1u);
    asked[next] = vec4<f32>(p, 0.0);
    asked_for[next] = place;
    return 0.0;
}
