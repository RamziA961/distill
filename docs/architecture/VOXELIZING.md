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

- [Distance and sign](#distance-and-sign)
- [Sparse fields](#sparse-fields)
- [The grid](#the-grid)
- [Room for the steps](#room-for-the-steps)
- [Staying within memory](#staying-within-memory)
- [Fitting in rounds](#fitting-in-rounds)
- [Starting from nothing](#starting-from-nothing)
- [Code](#code)

## Distance and sign

The distance at each point is the distance to the closest triangle, which is found with a
BVH built on the CPU. The sign comes from the generalized winding number. Unlike counting
crossings, this gives the right sign on open and self-overlapping meshes. If the BVH cannot
use a mesh, the mesh is skipped and the reason is logged.

## Sparse fields

A field is stored sparsely, in buffers that exist only on the GPU:

- A **coarse grid** holds the field's value at the corners of every cell of 8³ voxels.
- A **brick** of fine voxels is given to each cell, unless its corners prove that it is far
  from the surface.

Values are exact within the bricks, which cover 3 voxels around the surface, and more where
a step [reads further](PIPELINES.md#exact-values-where-steps-read). Elsewhere, values are
interpolated from the corners of the cell. They have the right sign, but the distance is
only approximate. As a result, the cost of a field grows with the square of the resolution,
not with its cube.

Bricks store half floats, measured in voxels instead of model units. Half floats take half
the memory of 32-bit floats. They are most precise near the surface, and measuring in voxels
keeps them in range whatever units the mesh uses. Shaders and the readback convert the
values, so scripts and the CPU see model units. The GPU has to support writing half floats
from a shader, which is checked at startup. Without this support, the app shows a message
and does not voxelize anything. In a browser, wgpu cannot request the support, so bricks
store 32-bit floats that are rounded like half floats (`crates/distill_gpu/src/format.rs`).

`SparseField` in `distill_core` reads the same layout on the CPU.

## The grid

The grid is a box of cubic voxels around the mesh. It has as many voxels as a cube whose
side is the resolution in the `VoxelResolution` resource (512 by default). Room for the
steps is added around that box in whole cells, so it does not change the size or position of
the voxels. The exception is a grid that would grow to more than eight times as many voxels,
or to more than 2,048 along one axis. Its voxels are made larger.

Because the voxels stay in place, a mesh that is voxelized again with different room can
copy the bricks it already had, and only the rest are sampled.

## Room for the steps

Steps can grow or move the model, so the grid leaves room around the mesh. Scripts do not
declare how much they need. Instead, distill measures how far the result reaches:

- **Before voxelizing**, a rough look runs the mesh and the steps only at the corners of
  cells, over the largest box the grid may take. A closer look then examines the area where
  the first one found a surface, to catch parts that are thinner than its cells. Voxelizing
  waits for both looks because it is much slower: on the example cow, a look takes about 12
  ms and voxelizing about 310 ms. This way, the mesh is voxelized once, on a grid that
  already has room for the result.
- **After each run**, a check of the grid's faces catches detail that is too fine for the
  looks, and the room is adjusted to fit.

The room follows these rules:

- Room depends on the solid, and never on the values around it. Those values can depend on
  the grid itself, which could make it grow and shrink forever.
- If the result is endless on one side, such as a ground plane, that side gets no room and
  is reported as cut.
- Some steps need the whole surface of their input, such as the built-in ones. They get room
  for that input too, even if later steps trim it, because any surface outside the grid
  would be missed. If the input is endless on one side, that side gets no room.
- The check after a run can add room, but it does not take back room that the look gave. A
  little too much room does not cost any detail, while a smaller grid would mean running
  everything again.
- Room changes in whole increments, and shrinks only when there is far more than needed.
  Dragging a value therefore rarely causes the mesh to be voxelized again.

## Staying within memory

A field may take as much memory as the `BrickBudget` resource allows (256 MiB by default)
and the GPU can hold. If the bricks of a mesh or of its steps would exceed this, the mesh is
voxelized with larger voxels. Its entity then has a `Coarsened` component, and the status
reports it.

The size of the voxels is decided before voxelizing. A run uses only the corners of cells to
decide where bricks go, so their number can be forecast. The forecast runs the mesh and the
steps at the corners of the exact grid they would use, and counts the bricks. If there are
too many, it tries a coarser grid. A forecast takes about a tenth of a second, while a run
that turns out not to fit takes seconds. It is made whenever the steps or the room change,
and always starts from the resolution that was set, so the outcome does not depend on
earlier steps.

Detail finer than a cell can need bricks that the corners do not reveal. On the models we
tried, this was a few in every hundred. The forecast therefore leaves some spare, and every
run is still checked. If a run needs more bricks, it runs again, or the mesh is voxelized
with larger voxels. The difference between the forecast and the actual number is used in
later forecasts for the same scripts. Without this, dragging a value could voxelize the mesh
too finely and then coarsen it again on every change.

If a run on a coarsened mesh uses clearly fewer bricks than expected, the bricks are counted
again. This is not done for scripts where a finer run then took too many, because coarse
voxels hide how many bricks finer ones would need.

While a mesh is being voxelized again, its entity keeps only the field that its preview
draws and, if its bricks can be copied, the mesh's own field.

## Fitting in rounds

A rough look and a forecast together make up a round, which applies to one set of steps.
`Fitting` tracks how far an entity's round has got, and all other code asks it. The mesh is
voxelized again only at the end of a round, once, with the room, resolution and depth that
the round found.

- Once a round has begun, it is finished even if the steps change in the meantime. The next
  round uses the steps as they are by then. If every change started a new round, the grid
  would not update until the user stopped dragging a value.
- A new round does not begin until the grid from the previous one is shown. Otherwise, a
  mesh that is slow to voxelize would keep starting again and never be seen.
- Everything that a grid is fitted to is held in one value, `Needs`: the steps, their room,
  how deep each field holds its values, the resolution and the budget. If the steps change,
  a new round begins. If anything else changes, only the bricks are counted again.
- A run's findings apply only to what it ran: its steps, how deep each of its fields held
  values, and the voxelized mesh it started from. Findings from a run of anything else never
  cause the mesh to be coarsened.
- If a run was dropped because it took too many bricks, it is made again when the budget is
  raised enough to allow it. If a mesh could not be voxelized, it is tried again the next
  time its grid is fitted.

What a round found is not remembered in case the same steps come back. A round takes only a
fraction of a second, and remembering would add more state to keep correct.

## Starting from nothing

An object with no mesh is processed in the same way, with substitutes for the two things
that a mesh provides:

- **Bounds: a work box**, which is a cube around the origin whose size the user sets. The
  grid, its room and the rough look are fitted to it as they would be to the bounds of a
  mesh, so shapes can extend past it. The grid is not fitted to the result, because the size
  of the voxels would then change with every edit.
- **A field: the same large distance everywhere.** A step that adds a shape can therefore
  use the same script as it would on a mesh. The distance is finite because steps that blend
  shapes calculate with it.

This field has no bricks, but it is exact everywhere, so the first step never needs more of
it than it has.

## Code

| Part | Where |
| --- | --- |
| BVH | `crates/distill_core/src/bvh.rs`, built for each mesh by `crates/distill_bevy/src/bvh.rs` |
| What a field starts from | `crates/distill_bevy/src/source.rs`, a work box in `crates/distill_core/src/work_box.rs` |
| Empty field | `crates/distill_gpu/src/blank.rs` |
| Grid | `crates/distill_core/src/grid.rs`, fitted in `crates/distill_bevy/src/voxelization/fitted.rs` |
| Voxelizer | `crates/distill_gpu/src/voxelize.rs` and `crates/distill_gpu/src/shaders/voxelize.wesl`, run by `crates/distill_bevy/src/voxelization/gpu_voxelize.rs` |
| Sparse fields | `crates/distill_gpu/src/sparse.rs` on the GPU, `crates/distill_core/src/sparse.rs` on the CPU |
| Values on the GPU | `crates/distill_gpu/src/format.rs` |
| Room | `crates/distill_bevy/src/voxelization/room.rs`, one part of what is fitted |
| Fitting a grid to its steps | `crates/distill_bevy/src/pipeline/fitting.rs`, by the systems in `crates/distill_bevy/src/pipeline/fitting/systems.rs` |
| Brick forecast | `crates/distill_bevy/src/pipeline/forecast.rs`, running steps at corners as rough looks do, by `crates/distill_bevy/src/pipeline/corners.rs` |
| Rough looks | `crates/distill_bevy/src/pipeline/rough.rs`, over the grids in `crates/distill_bevy/src/voxelization/looks.rs` |
| Brick budget | `crates/distill_bevy/src/voxelization/budget.rs` |
