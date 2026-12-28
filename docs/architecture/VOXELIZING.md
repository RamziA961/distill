# Voxelizing

This page explains how a mesh becomes a field on the GPU. It is part of the
[architecture](../ARCHITECTURE.md).

```mermaid
flowchart LR
    mesh["Mesh"] --> bvh["BVH"]
    bvh --> look["Rough look<br/>where the result reaches"]
    look --> grid["Grid<br/>the mesh and its room"]
    grid --> vox["Voxelize<br/>corners, then bricks"]
    vox --> steps["The steps"]
    steps -->|"needs more room,<br/>or fewer bricks"| grid
```

- [What a field is](#what-a-field-is)
- [The grid](#the-grid)
- [Room for the steps](#room-for-the-steps)
- [Staying within memory](#staying-within-memory)
- [Fitting in rounds](#fitting-in-rounds)
- [Starting from nothing](#starting-from-nothing)
- [Where to start in the code](#where-to-start-in-the-code)

## What a field is

A field holds the distance to the nearest surface at every point of a grid, negative inside
the model. Exact values are only kept near the surface, in *bricks* of 8 × 8 × 8 voxels.
Elsewhere, there is one value for each corner of such a cell, and those in between are
interpolated. The cost of a field therefore grows with the square of the resolution, and not
with its cube.

Two shaders do this work, and explain it:
[`voxelize`](https://ramzia961.github.io/distill/docs/distill_gpu/shaders/voxelize/index.html)
finds the distances to a mesh, also if it has holes, and
[`sparse`](https://ramzia961.github.io/distill/docs/distill_gpu/shaders/sparse/index.html)
stores and reads a field.

The GPU has to support writing half floats from shaders, which is checked at startup.
Without this, the app logs an error and no model appears. Browsers cannot be asked for it,
so there the bricks take twice the memory.

## The grid

The grid is a box of cubic voxels around the mesh, with as many voxels as a cube whose side
is the `VoxelResolution` (512 by default). Room for the steps is added around it in whole
cells, so the voxels stay in place. A mesh that is voxelized again with different room can
then copy the bricks it already had.

A grid that would become too large gets larger voxels instead. The limits are eight times as
many voxels as without room, and 2,048 along one axis.

## Room for the steps

Steps can grow or move the model, so the grid leaves room around the mesh. Scripts do not
say how much they need. distill measures it:

- **Before voxelizing**, a rough look runs the mesh and the steps only at the corners of
  cells. Voxelizing waits for this because it is much slower: on the example cow, a look
  takes about 12 ms and voxelizing about 310 ms. The mesh is then voxelized once, on a grid
  that already has room for the result.
- **After each run**, a check of the grid's faces catches detail that is too fine for the
  look.

Three decisions keep this stable:

- **Room depends on the solid, and never on the values around it.** Those values can depend
  on the grid itself, which could make it grow and shrink forever.
- **A result that never ends**, such as a ground plane, gets no room on that side, and is
  reported as cut.
- **Too much room is kept.** It does not cost any detail, while a smaller grid would mean
  running everything again. Room therefore shrinks only when there is far more than needed.

Some steps need the whole surface of their input, such as the built-in ones. They get room
for that input too, even if later steps trim it.

## Staying within memory

A field may take as much memory as the `BrickBudget` allows (256 MiB by default) and the GPU
can hold. If the bricks of a mesh or of its steps would exceed this, the mesh is voxelized
with larger voxels. Its entity then has a `Coarsened` component, and the status reports it.

This is decided before voxelizing, by a forecast that counts the bricks at the corners of
cells. It takes about a tenth of a second, while a run that turns out not to fit takes
seconds. It always starts from the resolution that was set, so the outcome does not depend
on earlier steps.

Corners do not show detail finer than a cell, so the forecast leaves some spare, and every
run is still checked. What a run took beyond the forecast is used in later forecasts for the
same scripts. Without this, dragging a value could voxelize the mesh too finely and then
coarsen it again on every change.

## Fitting in rounds

A rough look and a forecast together make up a round, for one set of steps. The mesh is
voxelized again only at the end of a round, once, with everything that the round found.

- **A round is always finished**, even if the steps change in the meantime. If every change
  started a new round, the grid would not update until the user stopped dragging a value.
- **The next round waits until the new grid is shown.** Otherwise, a mesh that is slow to
  voxelize would keep starting again and never be seen.
- **A run's findings only apply to what it ran.** If the steps or the mesh have changed
  since, they never cause the mesh to be coarsened.
- **What a round found is not remembered** in case the same steps come back. A round takes
  only a fraction of a second, and remembering would add more state to keep correct.

## Starting from nothing

An object with no mesh is processed in the same way, with substitutes for the two things
that a mesh provides:

- **Bounds: a work box**, which is a cube around the origin whose size the user sets. Shapes
  can extend past it, as they can past a mesh. The grid is not fitted to the result instead,
  because the size of the voxels would then change with every edit.
- **A field: the same large distance everywhere.** A step that adds a shape can therefore
  use the same script as it would on a mesh.

## Where to start in the code

Each file starts with a comment that explains it.

| To change | Start at |
| --- | --- |
| How a mesh becomes a field | `Voxelizer` in `crates/distill_gpu/src/voxelize.rs` |
| When a mesh is voxelized, and on which grid | `crates/distill_bevy/src/pipeline/fitting.rs` |
| Room and rough looks | `crates/distill_bevy/src/voxelization/room.rs` |
| Resolution and memory | `crates/distill_bevy/src/voxelization/budget.rs` |
