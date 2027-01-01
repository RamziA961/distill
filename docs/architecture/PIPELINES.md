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
is loaded or changed. If an edit breaks it, the error is kept in the `Scripts` resource, and
the pipeline [stays as it was](#pipelines).

Scripts import the shared modules of the `distill` package: `script`, `sdf`, `space`,
`noise`, `pattern` and `lattice`. Their reference is generated from the comments in these
shaders. The app's list of functions, the reference served to agents and the
[Rust docs](https://ramzia961.github.io/distill/docs/distill_script/shaders/index.html) all
come from there, so there is nothing else to keep up to date. The tests compile every
example.
[`script`](https://ramzia961.github.io/distill/docs/distill_script/shaders/script/index.html)
explains how to write a script and how it is run.

### Modules

Steps that make parts of one shape often need the same sizes and functions. These go in a
module of the object, a named text that scripts and other modules import from, as in
`import object::wheel::radius;`.

- **A parameter of a module is one that its steps share.** Its value is loaded as each of
  them runs, just like their own, so dragging it compiles nothing.
- **Only the steps that use a module depend on it.** When it changes, they run again. While
  it does not compile, they are broken, and the others are not.
- **A mistake belongs to the module it is in.** Each is also compiled by itself, so the
  error has a line there, and the steps that it stops only name the module.
- **An object holds its modules**, as it holds its scripts, so it can be opened anywhere.

## Pipelines

A `Pipeline` is an asset that holds steps in order. Each step reads what the previous one
wrote, and runs either a script or a built-in operation. The scripts of the open object's
steps are held in memory and saved in the object's file.

**A value is kept in one place: the text of its script or module.** The panel, the
`set_value` command, the history and the status all read and change that text, so they
cannot disagree. A script that does not compile, or is half typed, still has its values.

**A ready-made step is only a script to add.** Its starting values are worked out from the
size of the result once, and written into the script. An object therefore contains
everything it needs, a change to the app's ready-made steps never changes a saved model, and
no step depends on the model's size while it runs. If the current result has not been
measured yet, the command to add one is refused as not ready.

A step that is switched off passes its input through unchanged.

**The model is always what one whole pipeline makes.** A step is broken if its script does
not compile, a value does not suit it, or the GPU refuses it. None of the current steps run
then. The steps from when all of them last worked run instead, also if the grid changes. If
the steps have never all worked, there is only what they start from. `PipelineStatus` says
which steps are broken, and exports are refused, as is setting the model's size. The other
steps wait as well because the model would otherwise be a mix of old and new sizes, which
might look right.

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

- **The steps run at the points that are asked for.** On a grid, a step looks up what the
  step before it stored, and what lies between two voxels is interpolated. For an exact
  mesh, the steps run one after another at the very points where the distance is needed, so
  nothing is lost between voxels.
- **A step can call the steps before it.** Many scripts also read their input beside the
  point, for example to see which way the surface faces. Such a step first writes down all
  the points that it needs. The steps before it run there, and then it runs again with the
  answers. Edges from before a blur or a web therefore stay as exact as any others.
- **Each script is compiled once, by itself.** Putting all steps into one shader would be
  simpler. But the GPU's driver copies a function to every place that calls it, so a few
  steps that read several points each would take minutes to compile.
- **Exactness costs time, and there is no limit.** The points multiply from step to step. A
  single blur is no problem, but the steps before three blurs in a row run about 36,000
  times for each distance. An export is something to wait for, so the user decides how long.
  They can cancel one from the Export panel at any time, and closing distill stops any
  other.
- **Scripts and the library are the same in both cases.** Only the small module that reads a
  script's input is replaced. A new library function therefore works in an exact mesh
  without further work.
- **The grid still finds the surface.** It says which cells the surface passes through, and
  only the vertices are placed exactly. This is quick, and the exact mesh has the same parts
  as the preview. A detail too small for the grid is missing from both.
- **Placing the vertices is ordinary code on the CPU.** All it needs is a way to ask for
  distances, and it asks for many at once, so that the GPU does the heavy part. It can be
  tested without a GPU, on shapes whose distance is known from a formula.
- **Parts that nearly touch keep their own vertices.** The mesh has a vertex between every
  eight neighbouring voxels that the surface passes through. Two separate pieces of the
  surface can pass between the same eight. Each then gets its own vertex, in the usual mesh
  too. If they shared one, triangles would stretch across the gap as spikes.
- **Every edge has two triangles.** Slicers and CAD programs need this to tell what is
  inside. Where the grid cannot tell whether two corners of the solid touch, the mesh keeps
  them apart. In rare places that would put four triangles at one edge, and the mesh joins
  them there. Only where the box cuts a model off is the mesh open.
- **Exact vertices matter more than perfect triangles.** Along a sharp edge, several
  vertices lie in one line, and a few of the thin triangles between them fold back on their
  neighbours, or cut through others nearby. A CAD program can refuse a mesh with triangles
  that cut through each other. Choosing how each quad is cut avoids most of these. Moving
  the vertices would avoid more, but would take them off the surface.
- **Imported meshes and built-in steps are refused.** They only exist on a grid, so there is
  nothing to ask for the distance between its voxels. The error names the step.
- **It works on another thread, from its own copy of the scripts.** The window stays usable.
  The GPU gets as many points at a time as it can do in about 10 ms, because the whole
  desktop waits for each batch.
