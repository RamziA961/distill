# Recipes: adding to a model

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Model on a plinth

1. **flat base** - cut the model flat where it will meet the plinth.
2. **plinth** - `op_smooth_union(d, plinth, k)` with a `round_box` or `cylinder` centred
   under the model, its top just above the cut so they overlap. `k` a little blend so they
   read as one piece.

## Pattern of holes or studs

**holes** - `op_difference(d, cylinder(repeat(p - first, spacing, count), r, half_height))`,
with `half_height` past the wall so each hole goes through. `repeat` copies the shape every
`spacing` along each axis, `count` copies either side of `first`; 0 on an axis means no
copies along it. Keep each copy within its spacing. Studs are the same with `op_union`.

## Hanging loop or handle

**loop** - `op_union(d, torus(rotate(p - where, axis, angle), radii))` with the torus
overlapping the model so they join; or `op_smooth_union` to fillet the joint. Find `where`
with `measure`: a few rays straight down over the top give its height, and the torus sits a
little below it so they overlap. A handle is a `capsule` from one point to another, both
inside the surface: check them with `measure`'s points, which are negative inside.
