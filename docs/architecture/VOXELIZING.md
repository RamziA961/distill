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
GPU's support, checked at startup; without it the app says so and voxelizes nothing.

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
- Room comes in whole steps and shrinks only once well past what is needed, so dragging a
  value rarely voxelizes again.

## Staying within memory

A field may take what the `BrickBudget` resource allows (256 MiB by default) and the GPU can
hold. When a mesh's bricks, or its steps', would pass that, the mesh is voxelized coarser,
and its entity keeps a `Coarsened` saying so, which the status reports. Once they would fit
finer, it is voxelized finer again, once for the same steps, so a mesh that does not fit
after all is not voxelized back and forth.

Finding the resolution and the room takes several tries, each voxelizing the mesh and
running the steps. So an entity remembers what its last sets of steps settled on, and steps
that come back, as when one is switched off and on, go straight there. Each run is checked
as always, so an outcome that no longer holds is put right. All are forgotten when the
source, the resolution or the budget changes.

While a mesh is voxelized again, its entity keeps only the field its preview draws and, if
its bricks can be copied, the mesh's own.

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
| What a field starts from | `crates/distill_bevy/src/source.rs` |
| Empty field | `crates/distill_gpu/src/blank.rs` |
| Grid | `crates/distill_core/src/grid.rs`, fitted in `crates/distill_bevy/src/voxelization/fitted.rs` |
| Voxelizer | `crates/distill_gpu/src/voxelize.rs` and `crates/distill_gpu/src/shaders/voxelize.wesl`, run by `crates/distill_bevy/src/voxelization/gpu_voxelize.rs` |
| Sparse fields | `crates/distill_gpu/src/sparse.rs` on the GPU, `crates/distill_core/src/sparse.rs` on the CPU |
| Values on the GPU | `crates/distill_gpu/src/format.rs` |
| Room | `crates/distill_bevy/src/voxelization/room.rs`, kept in step with the pipeline by `crates/distill_bevy/src/pipeline/room.rs` |
| What steps settled on | `crates/distill_bevy/src/pipeline/settled.rs` |
| Rough looks | `crates/distill_bevy/src/pipeline/rough.rs`, over the grids in `crates/distill_bevy/src/voxelization/looks.rs` |
| Brick budget | `crates/distill_bevy/src/voxelization/budget.rs` |
