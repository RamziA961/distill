# Recipes: reshaping a model

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Symmetric model

**mirror** - the ready-made `mirror` keeps the side its direction points to and puts its
reflection on the other. In a script, `sample_sdf(mirror(p, normal, offset))` does the same.
It starts at the middle of the bounds, which is only right for a model that sits square in
them: measure the extent of the part that should be symmetric (a slab through the head, say)
and mirror across its middle. Check which side is the good one with a render: the direction
points into the side that is kept. A half made to be mirrored should run on past the plane
by a few voxels, or a seam is left in the middle; add a built-in `true_distances` step after
the mirror before hollowing, or a wall can be left there too.

## Twisted or bent sculpture

**twist** - turn each height of the model about a vertical axis, usually through its middle,
by an angle that grows with the height. A quarter turn is 1.57 radians from bottom to top.
Parts far from the axis, like ears, swing a long way; render before going further. Twisting
breaks true distances, so hollow or offset before it, or add a built-in `true_distances`
step between the two; a wall hollowed before is twisted with the rest, so only after gives
an even one.

**bend** - the ready-made `bend` turns the model into an arc about its middle. The line that
bends keeps its length, so model the part straight, at the length it should have along the
curve, and bend it last. A part nearer the inside of the bend than the arc's radius,
`span / turn`, is squeezed, and one past it is lost: bend less, or make the part thinner. It
breaks true distances as a twist does. For a bend only part of the way along, set `span` to
that part and join straight parts on after.

## Rough scan, sharp edges, or parts that show their joins

**smooth** - the ready-made `smooth` averages the field over its `reach`, which softens
every edge and takes away detail finer than that. Flat faces stay where they are; thin parts
get thinner and can break, so measure the thinnest first. To soften one part alone, blend by
a mask: `mix(d, smoothed, mask)`.

## Thicker, thinner, or a looser fit

**offset** - the ready-made `offset` moves the surface out, or in with a negative distance.
For a part that goes in a hole, take the clearance off all round it. It needs true
distances, so put it before steps that bend the field.

## Rough or organic surface

**roughen** - the ready-made `noise`, or `d - depth * fbm(p / size, octaves)` in a script.
Keep `depth` a small fraction of the model's size. It bends the field, so it goes last, or
before a `true_distances`: see *Textured surface*.

## Textured surface

**texture** - the ready-made surfaces: `leather`, `wood` and `ripples` suit any shape as
they are. `knurl`, `hexagons`, `scales` and `weave` are flat patterns: `laid` 0 lays them on
from all sides, blended where the surface turns, and 1 wraps them round an upright line,
which runs on without a seam and leaves the ends plain. Wrapped, set `radius` to where the
surface is, or the pattern comes out stretched. 2 is for a shape that narrows to a point, as
an egg or a bud does: it is wrapped too, but gets smaller towards the top and the bottom.
There `radius` is the widest part's, and `centre_y` and `half_height` say how far up and
down the shape goes. Unlike the others it covers flat ends as well, so cut a flat base after
it.

- Make `size` ten voxels or more, or it blurs away, and `depth` a tenth to a quarter of it.
- It raises the surface by up to `depth`, so a part that must fit another needs that taken
  off, or the pattern kept off it. A negative `depth` presses it in instead.
- **With a hollow**, put it first, then a built-in `true_distances`, then the hollow or
  lattice: the wall is even, follows the pattern and takes no more material than it must.
- **After a hollow or a lattice** it is on every surface inside as well: raised, it thickens
  the wall and the rods, and pressed in it takes up to its depth off both sides. To keep it
  to the outside, edit the script to multiply the depth by a mask that is 0 inside, such as
  one by the distance from the middle, or from the shape the outside was made of.
- **On one part only**, edit the script: multiply the depth by a mask that is 1 there and
  falls to 0, such as `smoothstep(0.0, fade, p.y - from)`.
- **On one side only**, in a script of your own, lay a pattern from `distill::pattern` on
  with `onto` from `distill::space`.
- It bends the field, so a step that needs true distances goes before it, or after a
  `true_distances`.
