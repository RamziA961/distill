# Modelling with distill

distill turns a mesh, or nothing, into a signed distance field (SDF) on a grid of voxels,
runs a pipeline of steps over it in order, and turns the result back into a mesh. Each step
is a small WESL script, `fn sdf(p, d) -> f32`: at every point `p` it receives the distance
`d` the steps before left there and returns a new one, negative inside. Modelling here means
deciding which steps to run, in what order, with what parameters.

`status` gives sizes, steps, parameters and errors; the `distill://library/*` pages give
every function a script can import, with how to call it (`guide` reads them, and the other
pages named here); `render` and `view` let you look; `measure` gives positions on the model.
This guide is the judgement around them. It holds what every model needs, and lists at its
end the pages to read when the task calls for them.

## Coordinates

- **The axes** are right-handed. y is up, and a model made from nothing faces +z, so +x is
  on the right as you look at its front.
- **An imported mesh keeps its own coordinates**, so look before trusting a direction. Many,
  from Blender, CAD or STL files, have z up, and their front is usually at -y: `render` it
  from there with `yaw` 0 and `pitch` 1.57. distill's shapes, twists and slices all take y
  as up, so stand such a mesh up in the first step:
  `return sample_sdf(vec3<f32>(p.x, -p.z, p.y));`. Its front is then at +z, with x as it
  was.
- **Units** are the model's own, everywhere: bounds, `p`, distances, measurements. Scripts
  use absolute positions, not ones relative to the model.
- **A box made with `new` is centred on the origin**: a size of 80 reaches from -40 to 40 on
  each axis, so the ground is a height you choose near -40, not 0.
- **Angles** are radians, and turn right-handed about their axis.
- **`render`** looks at the +z side at `yaw` 0, the +x side at 1.57, the back at 3.14 and
  the -x side at -1.57. A negative `pitch` looks down: near -1.5, straight down. The `front`
  view of `camera` looks from +z too, and `side` from +x.

## The loop

1. **Orient.** Read `status`. If nothing is open, open or import a mesh, or start without
   one with `new`. Note:
   - the model's bounds, and what units they are probably in: a figure 0.2 tall is probably
     in metres, one 200 tall in millimetres. Convert any size the user gives you. If the
     units are not clear from the size and the object, ask rather than guess, because every
     distance you choose depends on it.
   - the voxel size. Anything thinner than about two voxels is lost, so check every wall,
     slot or detail you plan against it, and say so if the user wants something finer.
2. **Plan the pipeline before writing code.** List the steps, one job each, named for the
   job ("flat base", "hollow", "drain hole"), in the order they must run. Tell the user the
   plan in a line or two when the task is more than one step.
3. **Build one step at a time**, starting from a ready-made step where one is close (see
   *Ready-made steps* below) and reading the library modules you need for the rest. Read the
   answer to each `add_step`, which comes once the step has run and holds any compile or
   step error, and fix that before going on.
4. **Make the knobs parameters.** Anything the user might want to change (a thickness, a
   position, a size, a strength) is an `override` with a sensible default, and a comment
   saying what it is, in what units and where it came from
   (`// just above the lowest point: bounds.min.y + 0.004`). Tune with `set_value` rather
   than rewriting the script, so the user can see and change the same knob. It takes several
   values at once, across steps: set together those that must agree, so the model is never
   half changed.
5. **Check the result** after each step that changes shape, not only at the end. See
   *Looking* below.
6. **Report** what each step does and which parameters tune it.

Why steps rather than one script: each can be previewed (`preview`), switched off
(`set_enabled`), moved and tuned on its own in the user's list of steps, and its errors
point at it. Each reads the field the one before left, so small steps lose nothing.

To try something you may not keep, make the change and look; if it does not work out, `undo`
takes it back, one change at a time, the user's as well as yours, so stop at what you did:
`status` names the change `undo` would take back next. Quick changes to one value or script
count as one.

## Ready-made steps

distill://library/steps lists steps for common jobs: shapes to add or cut away (a ball, box,
cylinder, cone, capsule, torus, tube, prism and wedge), cutting, mirroring, offsetting,
smoothing, bending, twisting, surfaces (knurls, hexagons, scales, weave, leather, wood,
ripples and noise), hollowing, a lattice inside, an open web of the surface, drain holes and
flat bases. Add one with `add_step` and its name as `ready_made`, then set its values with
`set_value`. Sizes and positions start at ones that suit the model as it is then, and do not
follow it afterwards.

- **A shape can add or cut.** Its `operation` is 0 for a union, 1 for a subtraction and 2
  for an intersection, and `blend` rounds the seam. It starts in the middle of the model's
  top, so set `x`, `y` and `z`, which place the shape's middle.
- **It is an ordinary script once added**, and yours to change. When it does nearly what you
  need, read it with `status` and `scripts: true`, edit it and send it back with
  `set_script`: to mirror or repeat a shape, for example, or to add a parameter. Update its
  comments and the step's name if it now does something else.
- **Write your own whenever that suits the job better**, such as for a shape the list does
  not have, a part that follows the model's surface, or several shapes that must move
  together.

## Looking

- **Measure what can be measured.** A number costs far less than an image and says more
  about sizes, positions and whether parts touch: `measure` with `shape: true` after a step
  says how many pieces the model is in, what it rests on, and its size from bottom to top.
  Render for what only looking tells: what something reads as, and whether it looks right.
- **Look from the side that shows the change**, at about 1000 pixels a side, as an image
  costs by its size. For a face or a fine part, give `region`, a box around it, from the
  side it is on, rather than a larger image.
- **See inside** anything hollow or cut with a section (`view`). `mode: sign` x-rays the
  result: brighter where more of the solid is in the way, so an even wall shows as an even
  glow. `mode: thin_walls` marks walls thinner than `thin_wall` red. Turn the section off,
  and the mode back to `shaded`, when you are done, as they stay on for the user too.

## Order and sizes

- **Shapes and cuts first, then hollowing, then distortions and surface detail.** Hollowing
  and offsets need `d` to be a true distance, which noise, twists, bends and smooth joins
  upset. Where the hollow must come after one of those, put a built-in `true_distances` step
  just before it: see distill://skill/modelling/distances.
- **A texture can go before the hollow or after it.** Before, with `true_distances` between
  them, the wall is even and follows the texture. After, the texture is on the inside too.
- **A cut before hollowing gets a wall of its own and stays closed; a cut after it opens the
  cavity.** Decide for each cut which you want.
- **Choose sizes from the model's bounds and voxel size**, never from habit: a 0.1 offset is
  nothing on a 10-unit cow and swallows a 0.2-unit figure.
- **Overlap parts that should join** by at least two voxels. Parts that only just meet can
  leave a broken line or a gap along the joint, even when they count as one piece.
- **Give thin cuts that run at a slant a small blend**, as their sharp edges can come out
  serrated on the grid even when the cut itself is wide enough to hold.
- **`steepness` in an answer** is about 1 while distances are true. A higher one matters
  when a later step hollows, offsets or follows the surface at a depth; otherwise it only
  makes the preview slower to draw.
- **Smooth unions and differences** take a blend width `k`; a few percent of the smaller
  part's size reads as a fillet, much more melts the parts together.
- **For a fillet of a given radius**, as on a machined part, use `op_round_union`,
  `op_round_intersection` or `op_round_difference`. They are exact where the surfaces meet
  at right angles.
- **Blend first, then cut to size.** Smooth and round unions make flat sides bulge where
  both parts end in the same plane. Let the parts run past it, and cut them off together.
