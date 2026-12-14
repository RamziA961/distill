// Sphere tracing the field along a ray: where it first crosses the surface, and how many
// samples of the field it took to find out; how thick a wall is from its surface; and how
// much of a ray is inside the solid. Each crosses a cell without a brick in one step, as
// no surface comes within it, without sampling it: the field there is a few voxels or
// more from the surface on the side the ray was already on, and its values, its corners
// interpolated, cost many reads. The field's values steer them only in cells with bricks,
// where they are exact.

import distill_bevy::raymarch::field::{far_cell_exit, grid, sdf, steepness};

// Each step goes this share of the field's value, for a true distance. Between voxels the
// trilinear field can overstate the distance, so stepping all of it could cross a thin
// feature unseen.
const STEP_SCALE: f32 = 0.9;

// The share of the field's value each step goes: STEP_SCALE of a true distance, and less
// for a field steeper than one, whose values overstate the distance by `steepness`.
fn step_scale() -> f32 {
    return STEP_SCALE / steepness;
}
// The smallest step, in voxels, so the march cannot stall near the surface.
const MIN_STEP_VOXELS: f32 = 0.25;
// Steps of the search for the zero crossing once the march has stepped inside.
const REFINE_STEPS: u32 = 8u;

// Upper bound on a march's steps: enough to cross the grid's diagonal at the smallest step,
// so a ray that creeps along a surface or through a steep field reaches the far side of
// even the longest grid rather than stopping short of it. Every step goes at least the
// smallest step, so a march ends at the grid's edge before it takes this many.
fn max_steps() -> u32 {
    let diagonal = length(vec3<f32>(grid.resolution));
    return u32(ceil(diagonal / MIN_STEP_VOXELS)) + 1u;
}

// Where a ray met the surface, as a distance along it, or a negative value if it did not;
// and how many times it sampled the field to find out.
struct Trace {
    t: f32,
    samples: u32,
}

// Distance along the ray to where the field crosses zero, or a negative value if it does
// not before `t_end`, where the ray leaves the grid. A feature thinner than about a voxel
// may leave the field above zero all the way through, and is not drawn: the grid is too
// coarse to hold it, which is for its resolution to fix, not the march.
fn sphere_trace(origin: vec3<f32>, dir: vec3<f32>, t_end: f32) -> Trace {
    let min_step = grid.voxel_size * MIN_STEP_VOXELS;

    var d_outside = sdf(origin);
    var samples = 1u;
    if (d_outside < 0.0) {
        // The ray starts inside the solid. Like a mesh, it is not drawn from inside.
        return Trace(-1.0, samples);
    }
    var t_outside = 0.0; // the last t known to be outside the surface
    // Whether `d_outside` is the field at `t_outside`, not yet known past a cell crossed.
    var known = true;
    let steps = max_steps();
    for (var i = 0u; i < steps && t_outside < t_end; i++) {
        let skip = far_cell_exit(origin, dir, t_outside);
        samples += 1u;
        if (skip > t_outside) {
            t_outside = min(skip, t_end);
            known = false;
            continue;
        }
        if (!known) {
            d_outside = sdf(origin + dir * t_outside);
            known = true;
            if (d_outside < 0.0) {
                // The surface is within the hundredth of a voxel past the face the ray
                // came in by.
                return Trace(t_outside, samples);
            }
        }
        let step = max(d_outside * step_scale(), min_step);
        let t = min(t_outside + step, t_end);
        let d = sdf(origin + dir * t);
        if (d < 0.0) {
            let hit = zero_crossing(origin, dir, t_outside, d_outside, t, d);
            return Trace(hit, samples + REFINE_STEPS);
        }
        t_outside = t;
        d_outside = d;
    }
    return Trace(-1.0, samples);
}

// Where the field crosses zero between `lo`, outside, and `hi`, inside: regula falsi,
// halving the value kept at an end that stays put twice (the Illinois rule) so neither end
// stalls.
fn zero_crossing(
    origin: vec3<f32>,
    dir: vec3<f32>,
    lo_start: f32,
    d_lo_start: f32,
    hi_start: f32,
    d_hi_start: f32,
) -> f32 {
    var lo = lo_start;
    var d_lo = d_lo_start;
    var hi = hi_start;
    var d_hi = d_hi_start;
    var last_side = 0;
    for (var j = 0u; j < REFINE_STEPS; j++) {
        let t = lo + (hi - lo) * d_lo / (d_lo - d_hi);
        let d = sdf(origin + dir * t);
        if (d < 0.0) {
            hi = t;
            d_hi = d;
            if (last_side < 0) {
                d_lo *= 0.5;
            }
            last_side = -1;
        } else {
            lo = t;
            d_lo = d;
            if (last_side > 0) {
                d_hi *= 0.5;
            }
            last_side = 1;
        }
    }
    return lo + (hi - lo) * d_lo / (d_lo - d_hi);
}

// Steps of the walk into a wall that `wall_thickness` takes at most.
const WALL_STEPS: u32 = 64u;

// How far the solid reaches from `p`, on its surface, straight in along `-normal`, to within
// a quarter of a voxel: `limit` if it reaches that far. Inside the solid the field is at
// most `steepness` times the distance to the surface, so each step goes most of its share,
// and at least a quarter of a voxel.
fn wall_thickness(p: vec3<f32>, normal: vec3<f32>, limit: f32) -> f32 {
    let min_step = grid.voxel_size * MIN_STEP_VOXELS;
    var t = min_step;
    for (var i = 0u; i < WALL_STEPS; i++) {
        if (t >= limit) {
            return limit;
        }
        // Across a cell without a brick, inside as the walk was.
        let skip = far_cell_exit(p, -normal, t);
        if (skip > t) {
            t = skip;
            continue;
        }
        let d = sdf(p - normal * t);
        if (d >= 0.0) {
            // Out of the far side.
            return t;
        }
        t += max(-d * step_scale(), min_step);
    }
    return limit;
}

// How much of a ray lies inside the solid, and where it first does.
struct Inside {
    // The length inside, in the grid's units.
    length: f32,
    // Distance along the ray to where it is first inside, or a negative value if it never is.
    t_first: f32,
}

// How much of the ray from `origin` to `t_end` lies inside the solid. The field cannot
// change sign closer to a point than its value there over `steepness`, so each step goes
// most of that, inside or out, and at least a quarter of a voxel. A step whose ends differ
// in sign is split where the field between them, taken as linear, crosses zero: over a
// step so short it nearly is, so each crossing is placed far closer than the step.
fn inside_length(origin: vec3<f32>, dir: vec3<f32>, t_end: f32) -> Inside {
    let min_step = grid.voxel_size * MIN_STEP_VOXELS;
    var inside = Inside(0.0, -1.0);
    var t = 0.0;
    var d = sdf(origin);
    if (d < 0.0) {
        inside.t_first = 0.0;
    }
    // Whether `d` is the field at `t`, not yet known past a cell crossed; its sign is.
    var known = true;
    let steps = max_steps();
    for (var i = 0u; i < steps && t < t_end; i++) {
        let skip = far_cell_exit(origin, dir, t);
        if (skip > t) {
            // Across a cell without a brick, on the side the ray was on.
            let step = min(skip, t_end) - t;
            if (d < 0.0) {
                inside.length += step;
            }
            t += step;
            known = false;
            continue;
        }
        if (!known) {
            let here = sdf(origin + dir * t);
            known = true;
            // The surface is within the hundredth of a voxel past the face the ray came
            // in by: in there, if not before.
            if (here < 0.0 && d >= 0.0 && inside.t_first < 0.0) {
                inside.t_first = t;
            }
            d = here;
        }
        let step = min(max(abs(d) * step_scale(), min_step), t_end - t);
        let next = sdf(origin + dir * (t + step));
        if (d < 0.0 && next < 0.0) {
            inside.length += step;
        } else if (d < 0.0) {
            // Out of the solid, where the field crosses zero.
            inside.length += step * d / (d - next);
        } else if (next < 0.0) {
            // Into it.
            let enter = step * d / (d - next);
            inside.length += step - enter;
            if (inside.t_first < 0.0) {
                inside.t_first = t + enter;
            }
        }
        t += step;
        d = next;
    }
    return inside;
}
