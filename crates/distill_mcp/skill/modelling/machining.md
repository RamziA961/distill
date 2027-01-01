# Modelling for machining

For a part that the user has said is to be machined, on a CNC machine or by hand: cut out of
a solid block by a turning cutter, on a mill, or turned on a lathe. Use what they say of the
material, the machine and the shop. Where they say nothing, choose, and say what you
assumed, rather than ask.

## Say first what the part can be made from

**distill exports meshes, and many machine shops do not take a mesh for machining.** They
ask for a STEP file, which has true flat and round faces, and distill does not write one.
Some software for a mill of one's own does take an STL. Tell the user this before you start,
so that they can ask whoever will make the part.

A mesh also says nothing about how exact a size has to be, which holes get a thread, or how
smooth a face must be. List those for the user to pass on.

## What a cutter can reach

A cutter comes in from one direction, and everything it makes must be open to that side.

- **Choose the directions first.** Each is a side from which the part is cut, and each time
  it is turned over costs time and some accuracy. Plan for one or two, and put the pockets
  and holes on those sides.
- **Nothing can be cut inside a closed hollow**, so leave out `hollow`, lattices and webs.
  To make a part lighter, cut pockets that are open to one side, with ribs between them.
- **Avoid undercuts**, which are places that lie under an overhang, seen from the cutter.
- **Leave a way to hold it**: two flat, parallel sides for a vice, or a flat underside.
- **A part that is round about one axis** is turned on a lathe. Keep all of it round about
  that axis, apart from a few holes and flats.

Textures, noise, twists and soft blends can only be made by following them with a small
ball, line by line, which is slow. Keep to flat and round faces unless the user wants such a
shape.

## Corners and edges

- **Upright inside corners are always round**, as the cutter is. Give each pocket a corner
  radius, a little larger than the cutter's. A third of the pocket's depth is a good start,
  as a deep pocket needs a thick cutter. Use one radius throughout if you can.
- **Round the pocket's outline, not the cut.** `op_round_difference` rounds the rim of a
  pocket and leaves its upright corners sharp. Make the pocket from a flat outline with
  round corners instead:

  ```wgsl
  // `half` is half of the pocket's width and length, and `corner` the radius of its corners.
  let q = abs(p.xz) - half + corner;
  let outline = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - corner;
  return op_difference(d, raised(outline, p.y - top, depth));
  ```

  `raised` reaches `depth` both ways from `top`, so the pocket is open above.
- **If a part with square corners has to fit into a pocket**, cut a round hole into each
  corner, so that the part's corners have room.
- **Where a wall meets the floor of a pocket**, a sharp corner is easiest. A fillet there
  needs a cutter with round corners: make one only for strength, and smaller than the radius
  of the upright corners.
- **Outside edges may be sharp.** To break one, prefer a bevel to a rounded edge, as a bevel
  is cut with one common tool.
- **For a fillet where a boss stands on a plate**, use `op_round_union`.

## Holes

- **Make a hole with `cylinder`**, or the ready-made cylinder with `operation` 1, and with a
  diameter that drills come in.
- **Let it start and end in a flat face** that it meets at a right angle, as a drill slides
  off a slope.
- **Prefer a hole that goes right through.** A drill leaves the bottom of any other cone
  shaped. Keep holes short: beyond a few times their diameter they become difficult.
- **Do not model threads.** Model the plain hole, and tell the user which thread it is for.
- **Keep material around it**: a hole close to an edge or another hole leaves a thin wall,
  which bends away from the cutter.

## Sizes

**Work in millimetres from the start**: lay the part out with one model unit as one
millimetre, and call `set_size` with the length that you designed once the shape is there.
Put the sizes that several steps use in a module: see distill://skill/modelling/modules.

**For parts that fit together**, keep the gap as a parameter and say what you chose. How
exact the fit becomes is up to the shop, so name the sizes that matter.

**Export with `sharp_edges`.** The standard mesh rounds every edge off by about half a
voxel. With `sharp_edges`, edges stay sharp, and faces lie where the scripts put them. It
does not work for an imported mesh or with built-in steps, as those only exist as voxels, so
make the part from nothing and leave built-in steps out. Details under two voxels are lost
either way: compare the `voxel_size` with the sizes that matter, and tell the user if it is
too coarse for them.

## Check it

- **Undercuts**: `measure` a grid of rays in each direction of cutting. A ray that leaves
  the solid and enters it again has passed a place that this direction cannot reach. Another
  one must reach it.
- **Closed spaces**: `shape: true` must give a `space_count` of 0, and one piece.
- **A corner's radius**: start a ray in the middle of the circle that the corner is part of,
  and send it into the corner. It meets the wall after one radius. In a sharp corner it goes
  about 1.4 times as far.
- **Thin walls**: `view` with `mode: thin_walls`, and `thin_wall` set to the thinnest that
  the material allows.
- **The mesh**: the answer to an export counts what is wrong with it. With `sharp_edges`
  there are nearly always some `crossings`, where triangles cut through each other in tiny
  places along the edges. A CAD program may refuse the file for that, so tell the user, and
  offer the standard mesh, which rarely has any, as a second file.
- **The look from the cutter's side**: `render` from each direction of cutting. All that is
  to be cut should show in one of them.
