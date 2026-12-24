# Recipes: objects from shapes alone

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Suitcase

A carry-on suitcase; the same way suits any product with a body and parts fixed to it. Read
`distill://skill/modelling/from-nothing` first.

1. **new** - `size` a little over the height with the handle out. Plan the body's
   `half_width`, `half_height`, `half_depth` and `middle`, its height, with room under it
   for the wheels and over it for the handle: all the later steps are placed by these.
2. **body** - `op_union(d, round_box(p - centre, half_size, rounding))`.
3. **zip** - right after the body, while `d` is the body alone. A channel is
   `op_difference(d, max(-(d + depth), abs(p.z) - half_channel))`, the body's skin near its
   middle plane; a cord lying in it is `length(vec2(d + depth, p.z)) - radius`. Both follow
   the body around its corners at any size.
4. **grooves** - `op_smooth_difference` of a `capsule` on the front and, by `abs(p.z)`, the
   back, in a row with `repeat`.
5. **corner guards** - the body's shape grown by a thickness, kept only within a radius of
   the corner:
   `max(round_box(q, half_size, rounding) - thickness, length(q - half_size) - reach)` with
   `q = abs(p - centre)`, which is all eight at once.
6. **handles** - `capsule`s, their feet inside the body, joined with a small
   `op_smooth_union`. The pull handle is two `cylinder`s and a grip, its height a parameter.
   On the top they are placed by the body's height; one on the side, by its half width.
7. **wheels** - one corner's mount, fork and wheel, on all four by `abs(p.x)` and
   `abs(p.z)`, its middle at `half_width - inset`, so it moves with the case's own number.

The zip follows the body by itself. The corner guards, the wheels and any handle on the side
each hold a copy of the half width: to widen the case, set it to the same value in every
one, and check with an extent or a ray that each still touches. The grooves keep their
number and spacing, so the plain margins beside them grow: say so, or offer to spread them.
