# Recipes: adding to a model

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Model on a plinth

1. **flat base** - cut the model flat where it will meet the plinth.
2. **plinth** - a block or a disc centred under the model, its top just above the cut so
   that they overlap. A little blend makes them read as one piece.

## Pattern of holes or studs

One step can make the whole pattern, by repeating the point its shape is evaluated at:

**holes** - `op_difference(d, cylinder(repeat(p - first, spacing, count), r, half_height))`,
with `half_height` past the wall so each hole goes through. `repeat` copies the shape every
`spacing` along each axis, `count` copies either side of `first`; 0 on an axis means no
copies along it. Keep each copy within its spacing. Studs are the same with `op_union`.

## Hanging loop or handle

**loop** - a torus overlapping the model so they join, with some blend to fillet the joint.
It lies flat until it is turned to face the way the hole should. Find its position with
`measure`: a few rays straight down over the top give the height there, and the bottom of
the ring goes a little below it.

**handle** - a `capsule` from one point to another is easiest as a script, with both ends
inside the surface: check them with `measure`'s points, which are negative inside.
