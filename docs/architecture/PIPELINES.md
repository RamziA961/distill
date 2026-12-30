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
- [Built-in steps](#built-in-steps)
- [What is measured, not declared](#what-is-measured-not-declared)
- [What a run reports](#what-a-run-reports)
- [Reading a field back](#reading-a-field-back)
- [Meshes with sharp edges](#meshes-with-sharp-edges)

## Scripts

Scripts are Bevy assets with the extension `.distill.wesl`. A script is compiled whenever it
is loaded or changed. If an edit breaks it, the last version that compiled keeps running,
and the error is kept in the `Scripts` resource.

Scripts import the shared modules of the `distill` package: `script`, `sdf`, `space`,
`noise`, `pattern` and `lattice`. Their reference is generated from the comments in these
shaders. The app's list of functions, the reference served to agents and the
[Rust docs](https://ramzia961.github.io/distill/docs/distill_gpu/shaders/index.html) all
come from there, so there is nothing else to keep up to date. The tests compile every
example.
[`script`](https://ramzia961.github.io/distill/docs/distill_gpu/shaders/script/index.html)
explains how to write a script and how it is run.

## Pipelines

A `Pipeline` is an asset that holds steps in order. Each step reads what the previous one
wrote, and runs either a script or a built-in operation. The scripts of the open object's
steps are held in memory and saved in the object's file.

**A value is kept in one place: its script's text.** The panel, the `set_value` command, the
history and the status all read and change that text, so they cannot disagree. A script that
does not compile, or is half typed, still has its values.

**A ready-made step is only a script to add.** Its starting values are worked out from the
size of the result once, and written into the script. An object therefore contains
everything it needs, a change to the app's ready-made steps never changes a saved model, and
no step depends on the model's size while it runs. If the current result has not been
measured yet, the command to add one is refused as not ready.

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
  result and to one scratch field. Only the voxelized mesh, the result and the previewed
  output are kept.
- **Unfinished work is never shown.** A run is spread over several frames, so it writes only
  to fields that are not being shown. These replace the shown fields when the run is done. A
  run that ran out of room for bricks is missing parts of the model, so it is never shown,
  and it runs again with more room.
- **Only one run happens at a time.** A change made during a run is handled by the next one,
  so the model updates while you drag a value.
- **Changing a value does not build anything.** Building a script for the GPU takes from
  milliseconds to seconds. The script therefore reads its values while it runs, and is
  normally only built again if something else in it changes.
- **A run waits for its scripts.** They are built in the background, so the app goes on
  drawing. Only then does the app know whether the GPU accepts them.

## Built-in steps

Two steps need to see more of the model than the one point a script works out, so they are
built in:
[`TrueDistances`](https://ramzia961.github.io/distill/docs/distill_gpu/struct.TrueDistances.html)
and
[`RemoveCrumbs`](https://ramzia961.github.io/distill/docs/distill_gpu/struct.RemoveCrumbs.html).
The user adds them like any other step.

A built-in step has no script to keep its values in, so the step holds them itself. Each
operation lists its settings, and the panel, commands, the status, the history and saved
objects treat them as they do a script's parameters.

## What is measured, not declared

A script does not say how far it moves the surface or how far from it the script reads.
distill finds out:

- **Where a step's bricks go.** A step first runs at the corners of every cell, and then in
  the cells near the surface that it makes. If the surface turns out to reach further, those
  cells get bricks too. If a run needs more bricks than it has, it runs again with room for
  more, within the [brick budget](VOXELIZING.md#staying-within-memory).
- **How far a step reads.** Values are exact only in bricks, so each field needs bricks as
  far from its surface as the next step reads. If a step reads further than was measured
  before, the run is repeated. For the same steps this distance only grows, so the runs
  settle.

## What a run reports

- **Whether each field is whole**, meaning that it has every brick it needs. A field that is
  not whole is never read back, and exports and measurements report the problem instead. If
  a surface still reached past its bricks, the status names the step.
- **How steep each kept field is.** Scripts can make a field change faster than a true
  distance does, and the preview takes shorter steps to match.
- **Whether the pipeline has settled.** This means that the current script of every enabled
  step has compiled or failed to, that the last run has finished, and that nothing it found
  calls for another run. Exports, measurements, the control server's clients and the command
  line all wait for this.
- **What is being worked on** until then, such as compiling a step or voxelizing the mesh.
  This is not stored: it is worked out from what the model is waiting for, so it cannot go
  out of date. `distill_bevy` only says which kind of work it is, and the UI has the words
  for it.

## Reading a field back

Exports and measurements copy a field back to the CPU as a `SparseField`. The editor never
waits for the GPU while this happens, and neither do the exports of agents. The command line
does, and so does the control server to measure. The output of any step can be read. If it
was not kept, it is computed again first.

## Meshes with sharp edges

The usual mesh is made from the result's voxels, which rounds off every edge by about half a
voxel. An export can also keep them sharp, by asking the scripts themselves for the distance
at any point, which makes an exact mesh. Only developer builds offer this, because it does
not work for every object yet. These decisions shape it:

- **The scripts are joined into one function.** On a grid, a step looks up what the step
  before it stored. Here it calls the step before instead, so nothing is lost between
  voxels.
- **Scripts and the library are the same in both cases.** Only the small module that reads a
  script's input is replaced. A new library function therefore works in an exact mesh
  without further work.
- **The grid still finds the surface.** It says which cells the surface passes through, and
  only the vertices are placed exactly. This is quick, and the exact mesh has the same parts
  as the preview. A detail too small for the grid is missing from both.
- **Parts that nearly touch keep their own vertices.** The mesh has a vertex between every
  eight neighbouring voxels that the surface passes through. Two separate pieces of the
  surface can pass between the same eight. Each then gets its own vertex, in the usual mesh
  too. If they shared one, triangles would stretch across the gap as spikes.
- **Exact vertices matter more than perfect triangles.** Along a sharp edge, several
  vertices lie in one line, and a few of the thin triangles between them fold back on their
  neighbours. Choosing how each quad is cut avoids most of these. Moving the vertices would
  avoid more, but would take them off the surface.
- **A heavy step starts from a stored result.** A script that reads its input at many
  points, such as one that blurs, would run all the steps before it once for each. This
  multiplies with every such script, and compiling would take very long. Past a limit, the
  steps before are therefore not joined, and their result is read from the grid. Edges that
  they made are as round as in the usual mesh. The heavy step and everything after it are
  exact. If later steps would run the heavy step too often, it is read from the grid too.
- **An export has its own copy of that stored result.** It is computed again for the export,
  because the next run may write over the fields that a run kept, while the export still
  reads its own.
- **Not every pipeline can be joined.** Built-in steps and imported meshes are not functions
  of a point. A built-in step is refused by name, unless it comes before a heavy step and so
  is part of the stored result.
- **It works on another thread, from its own copy of the scripts.** The window stays usable,
  and an export can be cancelled. The GPU gets a few points at a time for the same reason.
