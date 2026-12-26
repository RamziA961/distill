# Recipes: containers

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Closed hollow with an opening

For anything that must stand, be hollow, and have a way in.

1. **flat base** - cut the bottom off a little above the lowest point (a few percent of the
   model's height), so the base is a usable flat face.
2. **hollow** - a wall whose thickness comes from what the user asked, else a few percent of
   the smallest dimension, and never under about four voxels. Running after the base cut
   gives the base a floor.
3. **slot** (or **opening**) - cut a shape away through the wall. Measure where the surface
   is there, and make the shape taller than the wall is thick so it cuts right through.
4. Any second opening is another cut like it, deeper than the wall it goes through and not
   so deep that it reaches the far one.

Check with sections on two axes through the slot: the wall should be even and the slot
should open into the cavity.

## Vase, bowl or cup

1. **flat base** - as above. Cut before hollowing, so the base gets a floor.
2. **hollow** - as above.
3. **open top** - cut away everything above a height. This cut comes after hollowing so it
   opens the cavity; cut before, and the cut face would get a wall and close the top. If the
   top stays closed, check with a side section that the cut is below the cavity's ceiling.

The two cuts run on either side of the hollowing on purpose: a cut before it gets a wall, a
cut after it opens the cavity.

To make a vase from a shape rather than a model, start with `new` and a first step that adds
a cone or a capsule.
