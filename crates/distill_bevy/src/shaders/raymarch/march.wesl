// Marches a ray through the field by sphere tracing. There are three marches. The first finds
// where the ray first crosses the surface, and how many samples of the field this took. The
// second finds how thick a wall is, starting from its surface. The third finds how much of a ray
// is inside the solid.
//
// Each march crosses a clear cell in one step and does not sample it, because no surface comes
// near such a cell. The ray stays on the same side of the surface, a few voxels or more away from
// it. Interpolating the cell's values from its corners would also be slow. The marches therefore
// only use the field's values in cells with bricks, where they are exact. If parts of the field are
// missing, no cell counts as clear, and the marches have to use the values from the corners too.
//
// Inside a march, all lengths are in voxels, as the field's values are. What the functions take and
// return is in the grid's units.

import distill::sparse::{EMPTY, value_in};
import distill_bevy::raymarch::field::{
    CellOnRay, PAST_CELL, cell_on_ray, field_value, grid, steepness, voxel_coord,
};

// How far each step goes, as a share of the field's value, for a true distance. Between voxels,
// the interpolated field can be larger than the distance, so a full step could cross a thin
// feature without noticing it.
const STEP_SCALE: f32 = 0.9;

// How far each step goes, as a share of the field's value. This is STEP_SCALE for a true
// distance. It is less for a steeper field, whose values are too large by up to `steepness`.
fn step_scale() -> f32 {
    return STEP_SCALE / steepness;
}
// The smallest step, in voxels, so that the march does not get stuck near the surface.
const MIN_STEP: f32 = 0.25;

// The length of a march's next step. The ray is at `t`, in the cell `here`, and the field there is
// `d`: the further away the surface, the longer the step. If the cell has no brick, `d` is only a
// rough value and may be too large. The step then ends just past the cell, so that it cannot jump
// over something thin in the next one.
fn step_length(here: CellOnRay, t: f32, d: f32) -> f32 {
    let step = max(abs(d) * step_scale(), MIN_STEP);
    if (here.cell.slot == EMPTY) {
        return min(step, here.t_exit + PAST_CELL - t);
    }
    return step;
}

// The number of steps in the search for the zero crossing, once the march has stepped inside. The
// field is almost linear over the march's last step, so a few steps find it. More make no
// difference that can be seen, but every pixel of the model pays for them.
const REFINE_STEPS: u32 = 3u;

// The most steps that a march can take. This is enough to cross the grid's diagonal in the
// smallest steps, so a ray that creeps along a surface or through a steep field still reaches
// the far side of any grid. Only a step that ends at a cell's far side can be shorter than that,
// and there are few of those.
fn max_steps() -> u32 {
    let diagonal = length(vec3<f32>(grid.resolution));
    return u32(ceil(diagonal / MIN_STEP)) + 1u;
}

// Where a ray met the surface, as a distance along the ray, or a negative value if it did not.
// Also how many times it sampled the field to find out.
struct Trace {
    t: f32,
    samples: u32,
}

// Finds how far along the ray the field crosses zero. The result is negative if it does not do
// so before `t_end`, where the ray leaves the grid. In a feature thinner than about a voxel, the
// field may stay above zero all the way through, so the feature is not drawn. The grid is then
// too coarse for it, which only a higher resolution can fix.
fn sphere_trace(origin: vec3<f32>, dir: vec3<f32>, t_end: f32) -> Trace {
    let start = voxel_coord(origin);
    let t_far = t_end / grid.voxel_size;
    var samples = 1u;
    if (field_value(start) < 0.0) {
        // The ray starts inside the solid. Like a mesh, the solid is not drawn from inside.
        return Trace(-1.0, samples);
    }
    var t = 0.0;
    var here = cell_on_ray(start, dir, t);
    // The last t known to be outside the surface, and the field there. After crossing a cell, the
    // value is not known.
    var t_outside = 0.0;
    var d_outside = 0.0;
    var known = false;
    let steps = max_steps();
    for (var i = 0u; i < steps; i++) {
        if (t >= here.t_exit) {
            here = cell_on_ray(start, dir, t);
        }
        samples += 1u;
        if (here.is_clear) {
            t = here.t_exit + PAST_CELL;
            known = false;
            if (t >= t_far) {
                break;
            }
            continue;
        }
        let d = value_in(here.cell, start + dir * t);
        if (d < 0.0) {
            if (!known) {
                // The surface is within the hundredth of a voxel just past the face through which
                // the ray entered.
                return Trace(t * grid.voxel_size, samples);
            }
            let hit = zero_crossing(start, dir, t_outside, d_outside, t, d);
            return Trace(hit * grid.voxel_size, samples + REFINE_STEPS);
        }
        if (t >= t_far) {
            break;
        }
        t_outside = t;
        d_outside = d;
        known = true;
        t = min(t + step_length(here, t, d), t_far);
    }
    return Trace(-1.0, samples);
}

// Finds where the field crosses zero between `lo`, outside, and `hi`, inside. This uses regula
// falsi with the Illinois rule: if one end stays in place twice, the value kept for it is
// halved, so that neither end gets stuck.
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
        let d = field_value(origin + dir * t);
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

// The most steps that `wall_thickness` takes into a wall.
const WALL_STEPS: u32 = 64u;

// How far the solid reaches from `p`, a point on its surface, straight inwards along `-normal`.
// The result is right to within a quarter of a voxel, and is `limit` if the solid reaches that
// far. Inside the solid, the field is at most `steepness` times the distance to the surface.
// Each step therefore goes most of the field's value divided by `steepness`, and at least a
// quarter of a voxel.
fn wall_thickness(p: vec3<f32>, normal: vec3<f32>, limit: f32) -> f32 {
    let start = voxel_coord(p);
    let t_limit = limit / grid.voxel_size;
    var t = MIN_STEP;
    var here = cell_on_ray(start, -normal, t);
    for (var i = 0u; i < WALL_STEPS; i++) {
        if (t >= t_limit) {
            return limit;
        }
        if (t >= here.t_exit) {
            here = cell_on_ray(start, -normal, t);
        }
        // Cross a clear cell. The walk was inside before it, and still is after it.
        if (here.is_clear) {
            t = here.t_exit + PAST_CELL;
            continue;
        }
        let d = value_in(here.cell, start - normal * t);
        if (d >= 0.0) {
            // This is past the wall's far side.
            return t * grid.voxel_size;
        }
        t += step_length(here, t, d);
    }
    return limit;
}

// How much of a ray is inside the solid, and where it first goes inside.
struct Inside {
    // The length inside the solid, in the grid's units.
    length: f32,
    // The distance along the ray to where it first goes inside, or a negative value if it never
    // does.
    t_first: f32,
}

// How much of the ray from `origin` to `t_end` is inside the solid. The field cannot change sign
// closer to a point than its value there divided by `steepness`. Each step therefore goes most
// of that distance, inside or outside, and at least a quarter of a voxel.
//
// If the two ends of a step have different signs, the step is split where the field crosses
// zero, assuming that it is linear between them. This is almost true over such a short step, so
// the crossing is much more precise than the length of the step.
fn inside_length(origin: vec3<f32>, dir: vec3<f32>, t_end: f32) -> Inside {
    let start = voxel_coord(origin);
    let t_far = t_end / grid.voxel_size;
    var inside = Inside(0.0, -1.0);
    var t = 0.0;
    var d = field_value(start);
    if (d < 0.0) {
        inside.t_first = 0.0;
    }
    // Whether `d` is the field at `t`. After crossing a cell, the value is not known yet, only
    // its sign.
    var known = true;
    var here = cell_on_ray(start, dir, t);
    let steps = max_steps();
    for (var i = 0u; i < steps && t < t_far; i++) {
        if (t >= here.t_exit) {
            here = cell_on_ray(start, dir, t);
        }
        if (here.is_clear) {
            // Cross a clear cell. The ray stays on the side of the surface that it was on.
            let step = min(here.t_exit + PAST_CELL, t_far) - t;
            if (d < 0.0) {
                inside.length += step;
            }
            t += step;
            known = false;
            continue;
        }
        if (!known) {
            let entered = value_in(here.cell, start + dir * t);
            known = true;
            // The surface is within the hundredth of a voxel just past the face through which
            // the ray entered. If the ray was not inside before, it goes inside there.
            if (entered < 0.0 && d >= 0.0 && inside.t_first < 0.0) {
                inside.t_first = t;
            }
            d = entered;
        }
        let step = min(step_length(here, t, d), t_far - t);
        if (t + step >= here.t_exit) {
            here = cell_on_ray(start, dir, t + step);
        }
        let next = value_in(here.cell, start + dir * (t + step));
        if (d < 0.0 && next < 0.0) {
            inside.length += step;
        } else if (d < 0.0) {
            // The ray leaves the solid where the field crosses zero.
            inside.length += step * d / (d - next);
        } else if (next < 0.0) {
            // The ray enters the solid there.
            let enter = step * d / (d - next);
            inside.length += step - enter;
            if (inside.t_first < 0.0) {
                inside.t_first = t + enter;
            }
        }
        t += step;
        d = next;
    }
    return Inside(inside.length * grid.voxel_size, inside.t_first * grid.voxel_size);
}
