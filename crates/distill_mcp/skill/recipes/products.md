# Recipes: objects from shapes alone

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## A body with parts fixed to it

Read `distill://skill/modelling/from-nothing` first. These are ways to make parts that many
products share; use the ones yours needs.

- **Plan the body first**: its size, its middle, and the room it needs around it for parts
  that stick out. The later parts are placed by these numbers.
- **Plan each face that several parts share.** Write down where each part sits on it and how
  wide it is, so that a seam, a handle and a foot do not land on each other.
- **A seam or groove around the body** follows it by itself if it is made from the body's
  skin while `d` is still the body alone. `max(-(d + depth), abs(p.z) - half_width)` is a
  channel around the middle plane, to cut away; `length(vec2(d + depth, p.z)) - radius` is a
  cord lying in it. Subtract an offset from `p.z` to move either off the middle.
- **Guards on the corners** are the body's own shape grown by a thickness, and kept only
  near the corner. With `q = abs(p - centre)`, one expression makes all eight:
  `max(round_box(q, half_size, rounding) - thickness, length(q - half_size) - reach)`.
- **Parts that stand out**, such as handles, start inside the body, so that they join it. A
  little blend fillets the joint.
- **Parts at every corner**, such as feet or wheels, are one part drawn at `abs(p.x)` and
  `abs(p.z)`. Place it by its distance in from the body's side, so it moves with the side.

## Changing its size afterwards

What follows the body's skin changes with it. Every other part placed by the size that
changed holds a copy of it: set the new value in each of those steps, then check with an
extent or a ray that each part still touches. Repeated parts keep their number and spacing,
so the plain margins beside them grow: say so, or offer to spread them.
