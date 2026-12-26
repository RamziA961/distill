# Pipelines and scripts

How a pipeline's steps turn a voxelized mesh into a model, part of the
[architecture](../ARCHITECTURE.md).

```mermaid
flowchart LR
    object["Open object"] --> pipeline["Pipeline<br/>steps and values"]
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

Scripts are Bevy assets, `.distill.wesl` files loaded as text, as Bevy's shader loader
claims plain `.wesl`. They compile whenever they load or change. The last version that
compiled keeps running past a broken edit, whose error is kept in the `Scripts` resource.

What a script returns is kept a number the grid can hold: NaN gives way to its input, and
any value stays within the grid's diagonal.

Scripts import the shared WESL modules of package `distill`: `script`, `sdf`, `space`,
`noise` and `pattern`. The reference a script author reads is made from their source, from
each item documented with `///`, so `///` marks what a script may use.

## Pipelines

A `Pipeline` is an asset: steps in order, each reading what the step before wrote. A step's
`StepKind` says what it runs: a script with its own values, or an `Operation` built in, for
work no script can do as each point of a script runs on its own. The open object's steps
hold their scripts in memory, and are saved in its file.

A ready-made step is only a script to add: what its values start at is worked out from the
model once and written in as their defaults. The size they come from is the result's
(`src/object/size.rs`), measured when asked for and kept with the change to the steps it
came after: while there is none for the steps as they stand, the command to add one is
refused as not ready. So the object holds all it needs, a change to the app's steps never
changes a saved model, and no step is worked out from the size as it runs.

A step switched off passes its input through. One the GPU refuses does too, and its error is
on the entity's `PipelineStatus`.

## Runs

A run starts when what the steps should compute changes: a script, a value, their order, the
previewed step or the voxelized mesh.

- **Every run computes every step from the voxelized mesh.** A step takes about a
  millisecond at 512³ where voxelizing takes hundreds, and a run that reads nothing another
  left cannot be thrown off by one dropped or still on its way.
- **Memory does not grow with the steps.** They write the result and one scratch field in
  turn, and the previewed step, when it is not the last, a field of its own. A settled
  pipeline holds the voxelized mesh, the result and the previewed output.
- **What is shown is never half done.** A run is spread over frames, so it writes only
  fields nothing shows, which replace the shown ones once it is done. One that ran out of
  room for bricks lacks parts of the model: it is never shown, and runs again with more.
- **Runs go one at a time.** A change made during one runs after it, so a value dragged
  shows as it goes.
- **GPU pipelines are built once for a script.** Building them takes from milliseconds to
  seconds, so a step keeps them while its script stays the same, and runs, rough looks and
  reading back share them. A change builds only the scripts it changed.
- **A value is not built in.** The script reads it from a uniform as it runs, so dragging
  one builds nothing. Only a parameter WGSL needs as a constant, such as an array's size,
  has pipelines for each value.
- **A run waits for its scripts.** Whether the GPU takes a script is known at once on a
  desktop, but only some time after in a browser, so runs and rough looks start once it is.

The main world names each field by a `FieldHandle`, and the render world, which holds them
in `SparseFields`, forgets a field once every handle to it is dropped.

## Distances made true again

A step that twists, bends, stretches or displaces a shape leaves its surface right and the
distances about it wrong, so a hollow or an offset after it comes out uneven. The built-in
`TrueDistances` operation measures them again from the surface. It is a step the user adds,
not done after each one: it takes several times as long as a script, softens sharp edges a
little, and only steps that rely on distances need it. It reads its input at the surface
alone, so the field before it holds no more than that.

It cannot see past the grid. The grid makes room for all of the shape it measures, but of
one with no end, such as a tilted ground plane, distances by the grid's edge can be too
large.

## A step's bricks

A step runs its script at every cell's corners first, then in the bricks of the cells near
its own output's surface. So its bricks follow the surface it makes, not every step's before
it. Two things keep detail the corners cannot see:

- a brick of the input that holds such detail, such as noise, is kept;
- a check of the bricks' faces gives bricks to cells the surface leaked into, a few rounds
  at most.

A run guesses how many bricks its steps need. One that runs out is run again with room for
more, within the [brick budget](VOXELIZING.md#staying-within-memory).

## Exact values where steps read

A step may read its input anywhere, but values are exact only in bricks. So each field holds
bricks as far from its surface as the step after it reads: its `Band`, and the voxelized
mesh's `MeshBand`.

How far each step reads is measured, never declared. A value counts as read only if nudging
it, by as much as interpolating it can be off, moves the step's result. The rough look
measures it first; a run that finds a step reading further raises it and is run again. For
the same steps it only grows, so runs settle.

## What a run reports

- **Whether each field is whole**, with every brick it needs, and whether it leaked past
  them. One that leaked is drawn and read voxel by voxel, and the status names its step. One
  that is not whole is never read back, so exports and measuring report it instead.
- **How steep each field it kept is.** Scripts can make a field change faster than a
  distance does, and the preview shortens its steps by it. Only voxels at the surface are
  measured, as interpolated values can overstate it and would slow the whole march.
- **Whether the pipeline has settled**: every enabled step's script compiled as it stands,
  the last run done, and nothing it found asking for another run, more room or other voxels.
  Exports, measuring, the control server's clients and the command line wait for it.

## Reading a field back

Exports and measuring copy a field back to the CPU as a `SparseField`. The editor never
waits for the GPU to do it; the command line and the control server do. Any step's output
can be read. One that was not kept is computed again first, just as its run did.

## Code

| Part | Where |
| --- | --- |
| Script assets | `crates/distill_bevy/src/script.rs`, compiled and checked by `crates/distill_gpu/src/script.rs` |
| Parameters and their values | `crates/distill_gpu/src/parameters.rs` |
| `@choices`, `@starts_at` and the comments on parameters | `crates/distill_gpu/src/attributes.rs` |
| The library | `crates/distill_gpu/src/shaders/`, its reference made by `crates/distill_gpu/src/shaders/reference.rs` |
| Ready-made steps | `src/ready_made.rs`, the size they start from in `src/object/size.rs`, their scripts and pictures in `assets/steps/` |
| Pipeline assets and status | `crates/distill_bevy/src/pipeline/assets.rs`, `crates/distill_bevy/src/pipeline/status.rs` |
| What should run | `crates/distill_bevy/src/pipeline/wanted.rs` |
| Asking for runs and taking them up | `crates/distill_bevy/src/pipeline/run.rs` |
| Recording a run | `crates/distill_bevy/src/pipeline/job.rs`, over the fields in `crates/distill_bevy/src/pipeline/fields.rs` |
| Programs | `crates/distill_bevy/src/steps.rs`, told by `crates/distill_gpu/src/building.rs` whether the GPU takes them |
| One step on the GPU, and its work in parts | `crates/distill_gpu/src/step.rs` and `crates/distill_gpu/src/step_work.rs`, with `script_entry.wesl`, `script.wesl` and `step.wesl` in `crates/distill_gpu/src/shaders/` |
| Measuring distances again from the surface | `crates/distill_gpu/src/true_distances.rs`, with `true_distances.wesl` in `crates/distill_gpu/src/shaders/` |
| Bands and reads | `crates/distill_bevy/src/pipeline/bands.rs`, `crates/distill_bevy/src/pipeline/reads.rs` |
| Bricks used, and running again | `crates/distill_bevy/src/pipeline/counts.rs` |
| Fields and `SdfData` | `crates/distill_bevy/src/sdf.rs` |
| Checks | `steepness.rs`, `faces.rs` and `extent.rs` in `crates/distill_gpu/src/` |
| Reading back | `crates/distill_gpu/src/readback.rs` |
