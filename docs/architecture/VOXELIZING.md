# Voxelizing

How a mesh becomes a field on the GPU, part of the [architecture](../ARCHITECTURE.md).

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

Each point's distance is to the closest triangle, found through a BVH built on the CPU. Its
sign comes from the generalized winding number, which is right on open and self-overlapping
meshes, where counting crossings is not. A mesh the BVH cannot use is logged and skipped.

## Sparse fields

A field is held sparsely, in buffers that exist only on the GPU:

- a **coarse grid** holds its value at the corners of every cell of 8³ voxels;
- a **brick** of fine voxels is given to each cell its corners cannot prove far from the
  surface.

Within the bricks, 3 voxels about the surface and more where a step
[reads further](PIPELINES.md#exact-values-where-steps-read), values are exact. Elsewhere
they are a cell's corners interpolated, with the right sign but only roughly the right
distance. So what a resolution costs goes with its square, not its cube.

Bricks hold half floats, in voxels rather than model units: half the memory of 32-bit
floats, finest near the surface, and in range whatever the mesh's units. Shaders and reading
back convert, so scripts and the CPU see model units. Writing them from a shader needs the
GPU's support, checked at startup; without it the app says so and voxelizes nothing. In a
browser, where wgpu cannot ask for that support, bricks hold 32-bit floats, rounded as half
floats are (`crates/distill_gpu/src/format.rs`).

`SparseField` in `distill_core` reads the same layout on the CPU.

## The grid

The grid is a box of cubic voxels around the mesh, as many as a cube of the
`VoxelResolution` resource's resolution has (512 by default). Its room adds whole cells
around that, so room changes neither the voxels' size nor where they lie, until the grid has
eight times the voxels or 2,048 along an axis; past that they are coarser.

As the voxels stay where they were, a mesh voxelized again for other room copies the bricks
it held and samples only the rest.

## Room for the steps

Steps can grow or move the model, so the grid leaves room around the mesh. Scripts declare
nothing: where the result reaches is measured.

- **Before voxelizing**, a rough look runs the mesh and the steps at cells' corners alone,
  over the largest box the grid may take. A closer look follows where that found a surface,
  for parts thinner than its cells. Voxelizing waits for both, as it is much the slower: on
  the example cow a look takes about 12 ms and voxelizing about 310. So the mesh is
  voxelized once, on a grid that already holds the result.
- **After each run**, a check of the grid's faces catches detail finer than the looks see,
  and room follows it.

Rules it keeps:

- Room follows the solid, never the values around it, which can depend on the grid itself
  and would grow and shrink it for ever.
- A result with no end on a side, such as a ground plane, gets no room there and is reported
  as cut.
- A step that needs all of its input's surface, such as `TrueDistances`, gets room for that
  input too, though the steps after trim it: a surface past the grid would be missed. An
  input with no end on a side gets none there.
- The check after a run gives more room, and takes none back that the look gave: a little
  too much costs no detail, while a smaller grid means running everything again.
- Room comes in whole steps and shrinks only once well past what is needed, so dragging a
  value rarely voxelizes again.

## Staying within memory

A field may take what the `BrickBudget` resource allows (256 MiB by default) and the GPU can
hold. When a mesh's bricks, or its steps', would pass that, the mesh is voxelized coarser,
and its entity keeps a `Coarsened` saying so, which the status reports.

How coarse is known before voxelizing. A run gives bricks by cells' corners alone, so a
forecast runs the mesh and the steps at the corners of the very grid they would run on, and
counts the bricks, trying a coarser one if there are too many. It takes about a tenth of a
second where a run that turns out not to fit takes seconds. It is made whenever the steps or
the room change, always starting from the resolution set, so what steps get does not depend
on those before them.

Detail finer than a cell can take bricks the corners do not show, a few in a hundred on the
models tried. So the count leaves some spare, and every run is still checked: one that needs
more is run again, or the mesh voxelized coarser. How much more a run took than was counted
goes into later forecasts of the same scripts, so a value dragged on them does not have the
mesh voxelized too finely, and then coarser, on every change. Should a run of a coarsened
mesh show clearly fewer than expected, its bricks are counted again; but not for scripts
where a finer run then took too many, as coarse voxels hide how many finer ones take.

While a mesh is voxelized again, its entity keeps only the field its preview draws and, if
its bricks can be copied, the mesh's own.

## Fitting in rounds

The look and the forecast make a round, for one set of steps: `Fitting` holds how far an
entity's has got, and everything else asks it. Only at the end of a round is the mesh
voxelized again, once, with the room, the resolution and the depth it found.

- A round begun is finished though the steps change meanwhile, and the next is for the steps
  as they then are. Starting over on each change would leave a value dragged on the grid it
  started from until the drag ended.
- No round begins before the last one's grid is shown, or a mesh slow to voxelize would be
  started again and never seen.
- All that a grid is fitted to is one value, `Needs`: the steps, their room, how deep each
  field holds its values, the resolution and the budget. Other steps begin a round; anything
  else that changes has only the bricks counted again.
- A run says something only of what it ran: its steps, how deep each of its fields held
  values, and the voxelized mesh it started from. One of anything else never has the mesh
  coarsened.
- A run dropped for taking too many bricks is made again if the budget rises to allow it,
  and a mesh that could not be voxelized is tried again when its grid is next fitted.

What steps settled on is not remembered for when they come back: a round takes a fraction of
a second, and remembering would be one more state to keep right.

## Starting from nothing

An object with no mesh takes the same way with a stand-in for the two things a mesh gives:

- **Bounds: a work box**, a cube about the origin whose size the user sets. The grid, its
  room and the rough look are fitted to it as to a mesh's bounds, so shapes can reach past
  it. The grid is not fitted to the result instead, as voxels would then change size with
  every edit.
- **A field: the same large distance everywhere**, so a step that adds a shape is the same
  script as on a mesh. It is finite, as steps that blend compute with it.

That field has no bricks and yet is exact everywhere, so what the first step reads of it
never asks for more.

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
