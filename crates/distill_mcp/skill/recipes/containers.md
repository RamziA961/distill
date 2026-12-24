# Recipes: containers

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Closed hollow with an opening

A piggy bank from the bunny; anything that must stand, be hollow, and have a way in.

1. **flat base** - `op_difference(d, plane(p, up, height))`. `height` a little above the
   lowest point (a few percent of the model's height), so the base is a usable flat face.
2. **hollow** - `shell(d, thickness)`. Thickness from what the user asked, else a few
   percent of the smallest dimension, and never under about four voxels. Running after the
   base cut gives the base a floor.
3. **slot** (or **opening**) -
   `op_difference(d, box(rotate(p - centre, axis, angle), half_size))` through the top wall.
   Find the top of the back with a top-down render and a section; make the box taller than
   the wall is thick so it cuts right through.
4. Any second opening (a plug hole underneath to get the contents out) is another
   `op_difference` step, a `cylinder` through the floor.

Check with sections on two axes through the slot: the wall should be even and the slot
should open into the cavity.

## Vase, bowl or cup

1. **flat base** - as above. Cut before hollowing, so the base gets a floor.
2. **hollow** - `shell(d, thickness)`, as above.
3. **open top** - `op_difference(d, plane(p, down, -top))` with `down` (0, -1, 0): the
   plane's half-space is everything above `top`, which the difference removes. This cut
   comes after hollowing so it opens the cavity; cut before, and the cut face would get a
   wall and close the top. If the top stays closed, check with a side section that `top` is
   below the cavity's ceiling.

The two cuts run on either side of the hollowing on purpose: a cut before `shell` gets a
wall, a cut after it opens the shell.

To make a vase from a shape rather than a model, start with `new` and a first step that adds
a `cone` or `capsule`.
