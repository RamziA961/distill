// The entry points appended to every script, which run its `sdf`: at every corner of the
// grid's cells, then at every voxel of the bricks `step.wesl` gives out, or at every corner
// for a rough look. Each first loads the script's values, which `distill_load_values`,
// written for the script, does.
//
// At a voxel of a brick within the output's band, where the script read values outside its
// input's bricks, it runs again with each nudged on its own by as much as interpolating it
// can be off, up and down, then all together: those that move its result should have been
// held, and the step notes how far out they lay. A rough look does the same with every value
// it reads, and notes how far from its input's surface the step read where it matters.

@compute @workgroup_size(4, 4, 4)
fn distill_script_corners(@builtin(global_invocation_id) corner: vec3<u32>) {
    distill_load_values();
    if (!distill::script::is_corner(corner)) {
        return;
    }
    let id = distill::script::corner_voxel(corner);
    let d = distill::script::input(id);
    distill::script::write_corner(corner, sdf(distill::script::voxel_center(id), d), d);
}

// Whether `sdf` at `p`, voxel `id`'s centre, where it gave `value`, moves with the
// `index`th value it read outside its input's bricks nudged up or down, or all of them for
// `ALL_READS`.
fn distill_moves_when_nudged(p: vec3<f32>, id: vec3<u32>, value: f32, index: u32) -> bool {
    distill::script::nudge(index, true);
    if (distill::script::result_moved(value, sdf(p, distill::script::input_as_read(id)))) {
        return true;
    }
    distill::script::nudge(index, false);
    return distill::script::result_moved(value, sdf(p, distill::script::input_as_read(id)));
}

// Finds which values `sdf` read outside its input's bricks at `p`, voxel `id`'s centre,
// where it gave `value`, its result depends on: each noted value nudged on its own, then,
// should none matter alone, all together. Whether any did.
fn distill_find_reads_that_matter(p: vec3<f32>, id: vec3<u32>, value: f32) -> bool {
    if (!distill::script::reads_can_be_off()) {
        return false;
    }
    let noted = distill::script::noted_read_count();
    var any = false;
    for (var index = 0u; index < noted; index++) {
        if (distill_moves_when_nudged(p, id, value, index)) {
            distill::script::depends_on_read(index);
            any = true;
        }
    }
    if (!any && distill_moves_when_nudged(p, id, value, distill::script::ALL_READS)) {
        distill::script::depends_on_reads(noted);
        any = true;
    }
    return any;
}

@compute @workgroup_size(9, 9, 1)
fn distill_script_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    distill_load_values();
    let slot = distill::script::brick_slot(group);
    if (!distill::script::is_brick(slot)) {
        return;
    }
    for (var z = 0u; z < 9u; z++) {
        let texel = vec3<u32>(local.xy, z);
        let id = distill::script::brick_voxel(slot, texel);
        let p = distill::script::voxel_center(id);
        distill::script::begin_reads(false);
        let value = sdf(p, distill::script::input_as_read(id));
        if (distill::script::reads_need_checking(value)
            && distill_find_reads_that_matter(p, id, value)) {
            distill::script::report_run_reads();
        }
        distill::script::write_brick(slot, texel, value, distill::script::input(id));
    }
}

@compute @workgroup_size(4, 4, 4)
fn distill_script_look(@builtin(global_invocation_id) corner: vec3<u32>) {
    distill_load_values();
    if (!distill::script::is_corner(corner)) {
        return;
    }
    let id = distill::script::corner_voxel(corner);
    let p = distill::script::voxel_center(id);
    distill::script::begin_reads(true);
    let value = sdf(p, distill::script::input_as_read(id));
    if (distill_find_reads_that_matter(p, id, value)) {
        distill::script::report_look_reads(value);
    }
    distill::script::write_corner(corner, value, distill::script::input(id));
}
