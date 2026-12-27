// The entry points that are added to every script. They run its `sdf` at every corner of the
// grid's cells, and then at every voxel of the bricks that `step.wesl` gives out. For a rough
// look, they run it only at the corners. Each entry point first loads the script's values with
// `distill_load_values`, a function generated for the script.
//
// They also find out how far from its input's surface the script really needs to read. Values
// outside the input's bricks are interpolated, so they can be slightly wrong. At each voxel of a
// brick within the output's band where the script read such values, it runs again, with one of
// those values at a time moved up and down by as much as it can be wrong. If no value matters
// alone, it runs once more with all of them moved together. If the result changes, the input
// should have held that value exactly, and the step records how far from the surface it was. A
// rough look does the same with every value that it reads.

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

// Whether the result of `sdf` changes when an input value is moved up or down. `p` is the centre
// of voxel `id`, and `value` is the result of `sdf` there. `index` says which of the values read
// outside the input's bricks to move, or is `ALL_READS` to move all of them.
fn distill_moves_when_nudged(p: vec3<f32>, id: vec3<u32>, value: f32, index: u32) -> bool {
    distill::script::nudge(index, true);
    if (distill::script::result_moved(value, sdf(p, distill::script::input_as_read(id)))) {
        return true;
    }
    distill::script::nudge(index, false);
    return distill::script::result_moved(value, sdf(p, distill::script::input_as_read(id)));
}

// Finds which of the values that `sdf` read outside its input's bricks matter to its result. `p`
// is the centre of voxel `id`, and `value` is the result of `sdf` there. Each recorded value is
// moved separately. If none of them matters alone, they are all moved together. Returns whether
// any of them mattered.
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
