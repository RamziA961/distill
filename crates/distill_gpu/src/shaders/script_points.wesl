// Runs a user's script at a list of points, wherever they are. This is for a mesh with sharp edges,
// which needs the distance between the voxels too. It is added to the end of a script, in the place
// of `script_entry.wesl`.
//
// The steps run one after another over the same points, and each gets the distances that the one
// before it left there. A script that also reads its input at other points gets those from
// `asked_input.wesl`. It then has to run several times, until all of them are known, and only the
// results of the last time count.
//
// `distill_before` is added below. It gives the distance that the step before left at `p`. This is
// `d`, unless the script never uses that. The steps before then do not run at `p` just for this, and
// it is asked for like any other point.

struct DistillPart {
    // Where the batch starts that these points are a part of, in the list.
    batch: u32,
    // The points to work on: where they start in the batch, and how many they are.
    first: u32,
    count: u32,
    // Whether no step has run at these points yet. Every distance is then `blank`.
    starts: u32,
    blank: f32,
}

@group(1) @binding(0)
var<uniform> distill_part: DistillPart;

@group(1) @binding(1)
var<storage, read> distill_points: array<vec4<f32>>;

// The distance at each point after the step before.
@group(1) @binding(2)
var<storage, read> distill_distances: array<f32>;

@group(1) @binding(3)
var<storage, read_write> distill_results: array<f32>;

@compute @workgroup_size(64)
fn distill_script_points(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= distill_part.count) {
        return;
    }
    distill_load_values();
    distill::script_input::begin_asking(distill_part.first + id.x);
    let i = distill_part.batch + distill_part.first + id.x;
    let d = select(distill_distances[i], distill_part.blank, distill_part.starts != 0u);
    let p = distill_points[i].xyz;
    var distance = sdf(p, d);
    // Where the script gives no number, the model stays as it was before.
    if (!distill::script::is_number(distance)) {
        distance = distill_before(p, d);
    }
    distill_results[i] = distill::script::kept(distance, d);
}
