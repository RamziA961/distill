# Recipes

Each recipe is a pipeline: steps in order, each with its job, the library functions it
uses, and the parameters worth exposing. Sizes are given relative to the model, since every
model differs; derive real values from `status`. Read the library module for how to call
each function.

## Contents

- Closed hollow with an opening (piggy bank, box, container)
- Vase, bowl or cup
- Model on a plinth
- Symmetric model
- Twisted or bent sculpture
- Pattern of holes or studs
- Hanging loop or handle
- Rough or organic surface

## Closed hollow with an opening

A piggy bank from the bunny; anything that must stand, be hollow, and have a way in.

1. **flat base** - `op_difference(d, plane(p, up, height))`. `height` a little above the
   lowest point (a few percent of the model's height), so the base is a usable flat face.
2. **hollow** - `shell(d, thickness)`, with `override depth: f32 = thickness;`. Thickness
   from what the user asked, else a few percent of the smallest dimension, and never under
   about four voxels. Running after the
   base cut gives the base a floor.
3. **slot** (or **opening**) - `op_difference(d, box(rotate(p - centre, axis, angle),
   half_size))` through the top wall. Find the top of the back with a top-down render and a
   section; make the box taller than the wall is thick so it cuts right through.
4. Any second opening (a plug hole underneath to get the contents out) is another
   `op_difference` step, a `cylinder` through the floor.

Check with sections on two axes through the slot: the wall should be even and the slot
should open into the cavity.

## Vase, bowl or cup

1. **flat base** - as above. Cut before hollowing, so the base gets a floor.
2. **hollow** - `shell(d, thickness)`, its depth declared as above.
3. **open top** - `op_difference(d, plane(p, down, -top))` with `down` (0, -1, 0): the
   plane's half-space is everything above `top`, which the difference removes. This cut
   comes after hollowing so it opens the cavity; cut before, and the cut face would get a
   wall and close the top. If the top stays closed, check with a side section that `top` is
   below the cavity's ceiling.

The two cuts run on either side of the hollowing on purpose: a cut before `shell` gets a
wall, a cut after it opens the shell.

To make a vase from a shape rather than a model, start from a `cone` or `capsule` unioned
into an empty field: a step returning just the shape replaces the model entirely.

## Model on a plinth

1. **flat base** - cut the model flat where it will meet the plinth.
2. **plinth** - `op_smooth_union(d, plinth, k)` with a `round_box` or `cylinder` centred
   under the model, its top just above the cut so they overlap. `k` a little blend so they
   read as one piece.

## Symmetric model

**mirror** - `sample_sdf(mirror(p, normal, offset))` copies the side in front of the plane
onto the side behind. The bounds' middle is only right for a model that sits square in
them: measure the extent of the part that should be symmetric (a slab through the head,
say) and mirror across its middle. Check which side is the good one with a render: the
normal points into the side that is kept.

## Twisted or bent sculpture

**twist** - `sample_sdf(twist(p - axis_point, rate) + axis_point)` twists about a vertical
axis through `axis_point`, usually the middle of the bounds. Each height turns by `rate`
times its height above `axis_point`, so the top turns `rate * height` against the bottom:
a quarter turn over the model's height is `rate = 1.57 / height`. Parts far from the
axis, like ears, swing a long way; render before going further. Twisting breaks true
distances, so hollow or offset before it, not after. Bending is the same with `bend`.

## Pattern of holes or studs

**holes** - `op_difference(d, cylinder(repeat(p - first, spacing, count), r, half_height))`,
with `half_height` past the wall so each hole goes through.
`repeat` copies the shape every `spacing` along each axis, `count` copies either side of
`first`; 0 on an axis means no copies along it. Keep each copy within its spacing. Studs
are the same with `op_union`.

## Hanging loop or handle

**loop** - `op_union(d, torus(rotate(p - where, axis, angle), radii))` with the torus
overlapping the model so they join; or `op_smooth_union` to fillet the joint. Find
`where` with `measure`: a few rays straight down over the top give its height, and the
torus sits a little below it so they overlap. A handle is a `capsule` from one point to
another, both inside the surface: check them with `measure`'s points, which are negative
inside.

## Rough or organic surface

**roughen** - `d - amount * fbm(p * frequency, octaves)`. `amount` a small fraction of the
model's size, `frequency` bumps per model unit. It bends the field, so it goes last: after
hollowing, cutting and every boolean.
