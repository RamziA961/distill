# Recipes: reshaping a model

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Symmetric model

**mirror** - `sample_sdf(mirror(p, normal, offset))` copies the side in front of the plane
onto the side behind. The bounds' middle is only right for a model that sits square in them:
measure the extent of the part that should be symmetric (a slab through the head, say) and
mirror across its middle. Check which side is the good one with a render: the normal points
into the side that is kept.

## Twisted or bent sculpture

**twist** - `sample_sdf(twist(p - axis_point, rate) + axis_point)` twists about a vertical
axis through `axis_point`, usually the middle of the bounds. Each height turns by `rate`
times its height above `axis_point`, so the top turns `rate * height` against the bottom: a
quarter turn over the model's height is `rate = 1.57 / height`. Parts far from the axis,
like ears, swing a long way; render before going further. Twisting breaks true distances, so
hollow or offset before it, or add a built-in `true_distances` step between the two; a wall
hollowed before is twisted with the rest, so only after gives an even one. Bending is the
same with `bend`.

## Rough or organic surface

**roughen** - `d - amount * fbm(p * frequency, octaves)`. `amount` a small fraction of the
model's size, `frequency` bumps per model unit. It bends the field, so it goes last: after
hollowing, cutting and every boolean.
