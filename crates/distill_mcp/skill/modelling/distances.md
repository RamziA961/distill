# Distances and the grid

## Keeping distances true

Several functions need `d` to be a true distance (its value is the real distance to the
surface): `shell`, offsets, and anything sized in model units near the surface. Some steps
keep it true, others bend it:

- **Keep it** (exact enough): shapes other than `ellipsoid`; `op_intersection` and
  `op_difference`, which are exact inside the solid, where `shell` reads; `op_union`, exact
  outside, though inside, where two parts meet, a later wall comes out a little thick;
  `rotate`, `onto`, `mirror`, unless the solid is cut off at its plane or just past it, a
  small offset; the round `op_*`, where the surfaces meet at right angles.
- **Bend it**: displacement (noise, patterns, ripples), `twist`, `bend`, the smooth `op_*`
  and a ready-made shape's `blend` near their seams, the round `op_*` at other angles,
  `ellipsoid`, `blur`. After these the field is steeper or shallower than a distance, so a
  later `shell` gives uneven walls and a later offset uneven growth. `status` gives the
  result's `steepness`: 1 for a true distance, more for a steeper field. A scale written as
  `sdf(p / s)` without multiplying back by `s` is the usual mistake.

To make them true again, add a built-in step after the one that bent them and before the
shell or offset: `add_step` with `built_in: "true_distances"` and no script. It measures the
distances again from the surface as it stands, which stays where it is, but for a voxel at
most at sharp edges. Add it only where a later step needs it: on a shape whose distances are
true already it does nothing but soften edges a little. Without it, a wall after a twist, a
bend or ripples can come out about half as thick as asked for in places.

## How the grid follows the steps

- A step declares nothing about how far it moves the surface or reads `d`: both are
  measured. Before the mesh is voxelized, a rough look at the result finds where it goes, so
  the grid leaves room for a step that turns or moves the model or adds a shape beyond it,
  and how far from its input's surface each step reads, so the field before it holds exact
  values that far, as a shell's inner wall or an offset needs. `status` shows `cut` where
  even the most room is not enough. A shape that runs on for ever, such as a ground plane or
  an endless rod, gets no room and is cut: intersect it with a box to bound it.
- Exact values cost memory: a step that reads many voxels from its input's surface, such as
  a thick shell or a large offset, can make the mesh voxelized coarser to fit, which
  `status` shows as the grid's `coarsened`, with the resolution set and the one used.
- The grid's `room` is how far the result goes past the bounds on each side. A lot of it,
  about the model's own size on every side, means larger voxels.
