# Modelling with distill

distill turns a mesh into a signed distance field (SDF) on a grid of voxels, runs a pipeline
of steps over it in order, and turns the result back into a mesh. Each step is a small WESL
script, `fn sdf(p, d) -> f32`: at every point `p` it receives the distance `d` the steps
before left there and returns a new one, negative inside. Modelling here means deciding
which steps to run, in what order, with what parameters.

The tools give you the hands and the facts: `status` gives sizes, steps, parameters and
errors; the `distill://library/*` resources give every function a script can import, with
how to call it; `render` and `view` let you look; `measure` gives positions on the model.
This guide is the judgement around them.

## The loop

1. **Orient.** Read `status`. If nothing is open, open or import first, or start with no
   mesh with `new` (see *Starting from nothing* below). Note:
   - the model's bounds and size, and what units they are probably in: a bunny 0.155 tall is
     in metres, one 155 tall in millimetres. Convert any size the user gives you. If the
     units are not clear from the size and the object, ask rather than guess, because every
     distance you choose depends on it.
   - the voxel size. Anything thinner than about two voxels is lost, so check every wall,
     slot or detail you plan against it.
   - the grid's `room` on each side of the bounds: as far as the result goes past them. A
     lot of room, about the mesh's own size on every side, means larger voxels.
   - `coarsened`, if the grid has it: the mesh is voxelized at fewer voxels than set, as the
     exact values its steps need would not fit in memory, so details are coarser.
2. **Look at the source.** `render` with `subject: source` from the views you need (front,
   side, top: `pitch` near -1.5 looks straight down) to learn where its features are. The
   mesh has no labels: "the back", "the ears", "the base" are found by relating renders to
   bounds. Then pin the features down to coordinates with `measure` (see *Measuring* below):
   where the ears start, the middle to mirror across, the top to sit a loop on. A section
   (`view`) at a known position shows the model's outline there: position runs from 0 at the
   grid's low side to 1 at its high side, so a coordinate `c` is at
   `(c - grid.min) / (grid.max - grid.min)`. A section can also tilt to face any
   `direction`, to look along a feature that is not square to an axis, such as a twisted
   part or a slot cut at an angle; position then runs along that direction.
3. **Plan the pipeline before writing code.** List the steps, one job each, named for the
   job ("flat base", "hollow", "coin slot"), in the order they must run (see *Order* below).
   Tell the user the plan in a line or two when the task is more than one step.
4. **Read the library modules you need**, then build one step at a time: `add_step`, read
   its answer (it comes back once the step has run, with the status beside it, so compile
   errors with their line and step errors are right there), and fix it before going on.
5. **Make the knobs parameters.** Anything the user might want to change (a thickness, a
   position, a size, a strength) is an `override` with a sensible default derived from the
   bounds, and a comment saying what it is and in what units. Tune with `set_value` rather
   than rewriting the script, so the user can see and change the same knob.
6. **Check the result** after each step that changes shape, not only at the end: `render`
   the result, from the side that shows the change, and turn a section on to see inside
   anything hollow or cut. For a print, `view` with `mode: thin_walls` and `thin_wall` set
   to the thinnest wall it can hold marks thinner walls red in renders. `mode: sign` x-rays
   the result: brighter where more of the solid is in the way, so a hollow shows its cavity
   and an even wall shows as an even glow. `subject: both` compares with the source. Turn
   the section off, and the mode back to `shaded`, when you are done with them, as they stay
   on for the user too.
7. **Report** what each step does and which parameters tune it.

Why steps rather than one script: each step can be previewed (`preview`), switched off
(`set_enabled`), moved and tuned on its own in the user's Pipeline window, and its errors
point at it. Each step reads the field the one before left, so small steps lose nothing.

## Two ways to change a model

- **Add or remove shapes**: build a shape from `distill::sdf` at coordinates read from the
  bounds and combine it with `d` (`op_union`, `op_difference`, their smooth versions).
  Moving and turning the shape uses `distill::space` on the point you evaluate it at:
  `box(rotate(p - centre, axis, angle), size)`.
- **Change the model itself**: read the input field at a moved point with `sample_sdf(...)`
  from `distill::script`, which mirrors, twists, bends or repeats the model rather than a
  shape. `d` is only the field at `p`; `sample_sdf` reads it anywhere.

Positions in a script are absolute model coordinates. Write them as parameters with their
derivation in a comment (`// just above the lowest point: bounds.min.y + 0.004`), so a later
change of mind is a `set_value`.

To try something you may not keep, make the change and look; if it does not work out, `undo`
takes it back, one change at a time, the user's as well as yours, so stop at what you did:
`status` names the change `undo` would take back next. Quick changes to one value or script
count as one.

## Starting from nothing

When there is no mesh to change, `new` starts an object whose steps add every shape. There
is then no source to measure and nothing to correct a guess, so decide more before writing.

- **Lay it out first.** Write down the main heights, widths and radii, about which axis or
  plane the thing is symmetric, and which way is up (y) and forward (z). Most of a figure or
  a product is a handful of numbers that the later parts are placed by.
- **Give `new` a `size` a little over the longest side.** The box sets the voxel size. One
  much too large makes every detail coarser; one too small still holds shapes past it, but
  takes more memory. It is centred on the origin: a size of 80 reaches from -40 to 40 on
  each axis, so the ground is a height you choose near -40, not 0.
- **Build large to small**: the body, then what is joined to it, then trim and small detail.
  Each step is `op_union(d, shape)`, or `op_smooth_union` where the parts should look grown
  together.
- **Steps do not share values.** A part placed by the body's width has a copy of that width
  of its own, and stays where it was when the body's is changed. So:
  - Follow the incoming shape where you can, as such a part needs no copy: a belt, band or
    seam is the skin of `d` between two planes,
    `max(d - thickness, abs(p.y - height) - half)`. Do it while `d` is still only the body,
    before anything it should not wrap is added.
  - Keep a shape and what must move with it, such as a buckle on its belt, in one step.
  - Give the copies left the same name in every step, with a comment saying whose they are.
    To resize the body, set every copy, then check that each part still touches it.
- **Mirror and repeat rather than write twice.** `vec3<f32>(abs(p.x), p.yz)` draws one side
  on both; folding the angle about an axis draws one claw, wheel or petal all around.
- **Fade a pattern out where it meets itself.** Folds or ridges running around an axis crowd
  together at it, and the field there becomes steep: multiply their depth by a `smoothstep`
  of the distance from the axis. A jump in `steepness` after a step is the sign.
- **Look as someone who will see it would.** That nothing failed says only that it compiled.
  Render the front (`yaw` 0 looks at the +z side), a side (1.57, the +x side), the back
  (3.14) and from above. See a face or a fine part with `region`, a box around it, from the
  side it is on, rather than with a larger image: about 1000 pixels a side is enough for
  either, and an image costs by its size. Ask what each part looks like without knowing what
  it was meant to be, and rework the ones that read as something else, look unfinished from
  behind, or give the wrong mood.
- **Check that parts touch.** Two parts that only look joined in a render can be apart:
  `measure` a ray through the joint, which should not leave the solid between them. Follow a
  bent part with a ray along each of its straight pieces, as one from end to end leaves the
  solid at the bend.

## Order, and keeping distances true

Several functions need `d` to be a true distance (its value is the real distance to the
surface): `shell`, offsets, and anything sized in model units near the surface. Some steps
keep it true, others bend it:

- **Keep it** (exact enough): shapes other than `ellipsoid`; `op_intersection` and
  `op_difference`, which are exact inside the solid, where `shell` reads; `op_union`, exact
  outside, though inside, where two parts meet, a later wall comes out a little thick;
  `rotate`, `mirror`.
- **Bend it**: displacement (noise, ripples), `twist`, `bend`, the smooth `op_*` near their
  seams, `ellipsoid`, `blur`. After these the field is steeper or shallower than a distance,
  so a later `shell` gives uneven walls and a later offset uneven growth. `status` gives the
  result's `steepness`: 1 for a true distance, more for a steeper field. A scale written as
  `sdf(p / s)` without multiplying back by `s` is the usual mistake.

So: shapes and booleans first, then hollowing, then distortions and surface detail last.

Cuts are the exception that needs thought, because a cut's place around `shell` decides what
it does. A cut before hollowing gets a wall of its own, so it stays closed: a flat base cut
first gives a floor. A cut after hollowing opens the cavity: a coin slot, a vase's open top,
a drain. Decide for each cut which you want.

## Measuring

Renders say what a feature is; `measure` says where it is. It answers from the field as the
pipeline leaves it, or as a chosen `step` leaves it, so it sees what earlier steps made:
measure a mirrored model after the mirror step, not the source. Ask for many things in one
call. Each answer gives the `voxel_size` it was measured at: places on the surface are found
to within about one, so smaller differences say nothing.

- **Extents**: the box around the solid within a region. Leave sides out to make slabs:
  `{"min": [null, 0.12, null]}` is everything above y = 0.12, so its box is the head and
  ears; narrow slabs up the model find where a part starts, ends or is widest.
- **Rays**: every place each ray crosses the surface, nearest first, alternating between
  entering the solid and leaving it. The first crossing of a grid of rays straight down is a
  height map, for sitting something on top; a ray from outside towards a feature finds its
  surface to attach to. The distances between crossings are thicknesses: a ray through a
  hollow model crosses four times (into the wall, into the cavity, into the far wall, out),
  and two crossings mean it is solid there; a slot or hole goes through where the ray leaves
  the solid and does not enter it again. Each crossing gives the surface's normal there,
  pointing out of the solid: which way to face a part attached at that point, and the way to
  cast a second ray in to measure a wall, since a ray crossing it at a slant measures it
  thicker. Where the wall's two sides face different ways, as on a curved shell, the ray in
  along the outside's normal can still cross aslant: cast back out from the far side,
  against the normal of the crossing there, to cross it square on.
- **Points**: the distance to the surface, negative inside: whether a point is in the solid,
  how deep, how thick a wall is from its middle.
- **Volume** (`volume: true`): the solid's volume in cubic model units, which is the
  material a print takes. Measure it before and after a hollow step to see what the hollow
  saves, or to check it hollowed at all.

Measure rather than read the mesh file: the file is only the source, before any step, and
parsing it costs far more than a call.

## Sizes

- Choose sizes from the model's bounds and voxel size, never from habit: a 0.1 offset is
  nothing on a 10-unit cow and swallows a 0.15-unit bunny.
- Features smaller than about two voxels vanish or break up; if the user wants something
  finer, say the grid cannot hold it.
- Smooth unions and differences take a blend width `k` in model units; a few percent of the
  smaller part's size reads as a fillet, much more melts the parts together.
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

## When something looks wrong

- **Inside-out or stray parts after importing**: render with `view` `mode: sign`. Red marks
  rays that meet the inside at the grid's edge, which should be outside: the mesh has holes
  the sign test could not close. Specks or slabs shown away from the model are stray inside
  regions.

- **Compile error**: the answer gives the line; the usual causes are a missing import, a
  misspelt name, or mixing integers and floats (`let n = 3;` is an `i32`, so `n * p.x`
  fails: write `3.0`).
- **Step error naming a parameter**: a `set_value` name that is not an `override` in the
  script (the status lists each step's parameters).
- **The result vanished or is everything**: a sign is flipped, usually an `op_difference`
  with its arguments swapped or a plane whose normal points the wrong way.
- **A wall has holes or a detail is missing**: thinner than two voxels; thicken it.
- **Uneven wall or offset**: a distortion runs before it; move the step earlier.
- **Cut off flat at a side**: the model left the grid; move or grow it less.
- **A step is `leaked` in the status**: its surface lies further from its input's surface
  than the field holds exact values, in detail finer than the field's cells, such as a thin
  cut or rod far from the model. There it can sit off by a voxel or more or break up, and
  measurements of it are approximate. Make the detail thicker.
- To find which step is to blame, `preview` the steps one by one or switch one off, or
  `measure` with `step` to compare what each one leaves.

## Recipes

`distill://skill/recipes` works through common objects as pipelines: a piggy bank or other
closed hollow, a vase or bowl, a model on a plinth, a symmetric model, a twisted sculpture,
a pattern of holes, a hanging loop, an object made from shapes alone. Read it when the task
resembles one of them; adapt the steps rather than copying them, since every model's sizes
and features differ.
