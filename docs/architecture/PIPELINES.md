# Pipelines and scripts

This page explains how the steps of a pipeline turn a voxelized mesh into a model. It is
part of the [architecture](../ARCHITECTURE.md).

```mermaid
flowchart LR
    object["Open object"] --> pipeline["Pipeline<br/>steps and scripts"]
    object --> sources["Scripts<br/>one per step"]
    sources --> compile["Compile<br/>keeps the last that worked"]
    compile --> run["Run<br/>every step from the mesh"]
    pipeline --> run
    run --> sdf["SdfData<br/>result and previewed output"]
```

- [Scripts](#scripts)
- [Pipelines](#pipelines)
- [Runs](#runs)
- [Distances made true again](#distances-made-true-again)
- [A step's bricks](#a-steps-bricks)
- [Exact values where steps read](#exact-values-where-steps-read)
- [What a run reports](#what-a-run-reports)
- [Reading a field back](#reading-a-field-back)
- [Code](#code)

## Scripts

Scripts are Bevy assets. They use the extension `.distill.wesl` and are loaded as text,
because Bevy's shader loader already handles plain `.wesl` files. A script is compiled
whenever it is loaded or changed. If an edit breaks it, the last version that compiled keeps
running, and the error is kept in the `Scripts` resource.

A script's return value is always turned into a number that the grid can hold. NaN is
replaced by the script's input, and every value is limited to the length of the grid's
diagonal.

Scripts import the shared WESL modules of the `distill` package: `script`, `sdf`, `space`,
`noise` and `pattern`. The reference for script authors is generated from the source of
these modules, by `shaders/reference.rs`. It parses each module, and lists the functions
documented with `///`, so `///` marks what a script may use. The app's list of functions and
the reference served to agents both come from it. Each function has examples in its
documentation, and the tests compile them as the app shows them.

## Pipelines

A `Pipeline` is an asset that holds steps in order. Each step reads what the previous one
wrote. The step's `StepKind` says what it runs: either a script or a built-in `Operation`.
Operations do work that scripts cannot, because a script handles each point on its own. The
scripts of the open object's steps are held in memory and saved in the object's file.

A value is kept in one place: its script's text. The panel, the `set_value` command, the
history and the status all read and change that text through `written.rs`, which reads each
declaration on its own. A script that does not compile, or is half typed, therefore still
has its values. Older objects kept values beside their scripts. When one is opened, its
values are written into the scripts.

A ready-made step is only a script to add. Its starting values are worked out from the model
once, and written into the script. They are based on the size of the result
(`src/object/size.rs`), which is measured on request and stored with the change to the steps
that it belongs to. If the current steps have not been measured yet, the command to add a
ready-made step is refused as not ready. Because of this design, an object contains
everything it needs, a change to the app's ready-made steps never changes a saved model, and
no step depends on the model's size while it runs.

A step that is switched off passes its input through unchanged. So does a step that the GPU
rejects, and its error is put in the entity's `PipelineStatus`.

## Runs

A run starts when something changes what the steps should compute: a script, a value, the
order of the steps, the previewed step or the voxelized mesh.

- **Every run computes every step from the voxelized mesh.** At 512³, a step takes about a
  millisecond, while voxelizing takes hundreds. A run also does not read anything that
  another run left behind, so it cannot be affected by a run that was dropped or has not
  finished.
- **Memory use does not grow with the number of steps.** The steps take turns writing to the
  result and to one scratch field. The previewed step gets its own field if it is not the
  last step. A settled pipeline holds the voxelized mesh, the result and the previewed
  output.
- **Unfinished work is never shown.** A run is spread over several frames, so it writes only
  to fields that are not being shown. These replace the shown fields when the run is done. A
  run that ran out of room for bricks is missing parts of the model, so it is never shown,
  and it runs again with more room.
- **Only one run happens at a time.** A change made during a run is handled by the next one,
  so the model updates while you drag a value.
- **GPU pipelines are built once per script.** Building them takes from milliseconds to
  seconds. A step therefore keeps its pipelines while its script stays the same, and runs,
  rough looks and reading back share them. A change rebuilds only the scripts that it
  affects.
- **Values are not compiled into the pipeline.** The script reads them from a uniform while
  it runs. If a script changes only in such numbers, it keeps its pipelines and is not even
  compiled again, so a drag can rewrite the script on every frame. The exceptions are
  parameters that WGSL needs as constants, such as the size of an array, and those that
  other parameters are worked out from.
- **A run waits for its scripts.** On the desktop, the app knows immediately whether the GPU
  accepts a script, but in a browser it finds out some time later. Runs and rough looks
  start once this is known.

The main world refers to each field with a `FieldHandle`. The render world holds the fields
in `SparseFields`, and drops a field when all of its handles are gone.

## Distances made true again

A step that twists, bends, stretches or displaces a shape puts the surface in the right
place, but the distances around it are wrong. A hollow or an offset after such a step comes
out uneven. The built-in `TrueDistances` operation fixes this by measuring the distances
again from the surface. It reads its input only at the surface, so the field before it does
not need to hold more than that.

The user adds this operation as a step, and it does not run automatically after every step.
It takes several times as long as a script, it softens sharp edges slightly, and only steps
that rely on distances need it.

It cannot see past the grid. The grid makes room for the whole shape that is measured, but
this is not possible for an endless shape, such as a tilted ground plane. In that case,
distances near the edge of the grid can be too large.

## Crumbs removed

A script sees one point at a time, so it cannot tell a crumb from the model. The built-in
`RemoveCrumbs` operation can. It labels the parts of the solid in each brick, joins the
parts that touch across bricks, and adds up the volume of each piece. A piece is loose if it
holds less than a hundredth of the largest.

The values around a loose piece are distances to that piece, and a later offset would bring
it back. The operation therefore writes the distance to the remaining surface there.
Everywhere else it copies its input exactly, so it does not soften edges and the field
before it has to hold as much as the step after it reads.

## A step's bricks

A step first runs its script at the corners of every cell, and then in the bricks of the
cells near the surface of its own output. Its bricks therefore follow the surface that it
makes, and not the surfaces of all the steps before it. Two mechanisms preserve detail that
the corners cannot show:

- If a brick of the input contains such detail, for example noise, it is kept.
- A check of the faces of the bricks finds cells that the surface leaked into, and gives
  them bricks. This is repeated for a few rounds at most.

A run estimates how many bricks its steps need. If it runs out, it runs again with room for
more, within the [brick budget](VOXELIZING.md#staying-within-memory).

## Exact values where steps read

A step may read its input anywhere, but values are exact only in bricks. Each field
therefore holds bricks as far from its surface as the next step reads. This distance is the
field's `Band`, or `MeshBand` for the voxelized mesh.

How far a step reads is always measured, never declared. To test whether a step reads a
value, the value is nudged by as much as interpolation could be off. It counts as read only
if the step's result changes. The rough look makes the first measurement. If a run finds
that a step reads further, the distance is raised and the run is repeated. For the same
steps the distance only ever grows, so the runs eventually settle.

## What a run reports

- **Whether each field is whole**, meaning that it has every brick it needs, and whether it
  leaked past its bricks. A leaked field is drawn and read voxel by voxel, and the status
  names its step. A field that is not whole is never read back, and exports and measurements
  report the problem instead.
- **How steep each kept field is.** Scripts can make a field change faster than a true
  distance does, and the preview shortens its steps to match. Steepness is measured only in
  voxels at the surface, because interpolated values can overstate it, which would slow down
  the whole march.
- **Whether the pipeline has settled.** This means that every enabled step's current script
  has compiled, that the last run has finished, and that nothing it found calls for another
  run, more room or different voxels. Exports, measurements, the control server's clients
  and the command line all wait for this.

## Reading a field back

Exports and measurements copy a field back to the CPU as a `SparseField`. The editor never
waits for the GPU while this happens, but the command line and the control server do. The
output of any step can be read. If it was not kept, it is first computed again, in the same
way as in its run.

## Code

| Part | Where |
| --- | --- |
| Script assets | `crates/distill_bevy/src/script.rs`, compiled and checked by `crates/distill_gpu/src/script.rs` |
| Parameters and how their values reach the GPU | `crates/distill_gpu/src/parameters.rs` |
| Reading and changing the numbers in a script's text | `crates/distill_gpu/src/written.rs` |
| `@choices`, `@starts_at`, `@min`, `@max`, `@nudge` and the comments on parameters | `crates/distill_gpu/src/attributes.rs` |
| The library | `crates/distill_gpu/src/shaders/`, its reference made by `crates/distill_gpu/src/shaders/reference.rs` |
| Ready-made steps | `src/ready_made.rs`, the size they start from in `src/object/size.rs`, their scripts and pictures in `assets/steps/` |
| Pipeline assets and status | `crates/distill_bevy/src/pipeline/assets.rs`, `crates/distill_bevy/src/pipeline/status.rs` |
| What should run | `crates/distill_bevy/src/pipeline/wanted.rs` |
| Asking for runs and taking them up | `crates/distill_bevy/src/pipeline/run.rs` |
| Recording a run | `crates/distill_bevy/src/pipeline/job.rs`, over the fields in `crates/distill_bevy/src/pipeline/fields.rs` |
| Programs | `crates/distill_bevy/src/steps.rs`, told by `crates/distill_gpu/src/building.rs` whether the GPU takes them |
| One step on the GPU, and its work in parts | `crates/distill_gpu/src/step.rs` and `crates/distill_gpu/src/step_work.rs`, with `script_entry.wesl`, `script.wesl` and `step.wesl` in `crates/distill_gpu/src/shaders/` |
| Measuring distances again from the surface | `crates/distill_gpu/src/true_distances.rs`, with `true_distances.wesl` in `crates/distill_gpu/src/shaders/` |
| Removing crumbs | `crates/distill_gpu/src/remove_crumbs.rs`, with `remove_crumbs.wesl` in `crates/distill_gpu/src/shaders/` |
| Bands and reads | `crates/distill_bevy/src/pipeline/bands.rs`, `crates/distill_bevy/src/pipeline/reads.rs` |
| Bricks used, and running again | `crates/distill_bevy/src/pipeline/counts.rs` |
| Fields and `SdfData` | `crates/distill_bevy/src/sdf.rs` |
| Checks | `steepness.rs`, `faces.rs` and `extent.rs` in `crates/distill_gpu/src/` |
| Reading back | `crates/distill_gpu/src/readback.rs` |
