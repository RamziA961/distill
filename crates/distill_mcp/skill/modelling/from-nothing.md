# Starting from nothing

When there is no mesh to change, `new` starts an object whose steps add every shape. There
is then no source to measure and nothing to correct a guess, so decide more before writing.

- **Lay it out first.** Write down the main heights, widths and radii, and about which axis
  or plane the thing is symmetric. Most of a figure or a product is a handful of numbers
  that the later parts are placed by.
- **Give `new` a `size` a little over the longest side.** The box sets the voxel size. One
  much too large makes every detail coarser; one too small still holds shapes past it, but
  takes more memory.
- **Build large to small**: the body, then what is joined to it, then trim and small detail.
  Each step is a ready-made shape, or a script that returns `op_union(d, shape)`. Use the
  shape's `blend`, or `op_smooth_union`, where the parts should look grown together, and
  `op_round_union` where a fillet has to have a given radius.
- **Steps do not share values.** A part placed by the body's width has a copy of that width
  of its own, and stays where it was when the body's is changed. So:
  - Follow the incoming shape where you can, as such a part needs no copy: a belt, band or
    seam is the skin of `d` between two planes,
    `max(d - thickness, abs(p.y - height) - half)`. Do it while `d` is still only the body,
    before anything it should not wrap is added. For a patch rather than a full band, bound
    the skin along the direction the surface faces there: bounded along another axis, it
    stretches where the surface turns away.
  - Keep a shape and what must move with it, such as a buckle on its belt, in one step.
  - Give the copies left the same name in every step, with a comment saying whose they are.
    To resize the body, set every copy, then check that each part still touches it.
- **Mirror and repeat rather than write twice.** `vec3<f32>(abs(p.x), p.yz)` draws one side
  on both; folding the angle about an axis draws one claw, wheel or petal all around.
- **Fade a pattern out where it meets itself.** Folds or ridges running around an axis crowd
  together at it, and the field there becomes steep: multiply their depth by a `smoothstep`
  of the distance from the axis. A jump in `steepness` after a step is the sign.
- **Look as someone who will see it would.** That nothing failed says only that it compiled.
  Render the front, a side, the back and from above, and the finest part closely. Ask what
  each part looks like without knowing what it was meant to be, and rework the ones that
  read as something else, look unfinished from behind, or give the wrong mood.
- **Check that parts touch.** Two parts that only look joined in a render can be apart:
  `measure` with `shape: true` gives a `piece_count` above 1 for them. For how well they are
  joined, send a ray through the joint, which should not leave the solid between them.
  Follow a bent part with a ray along each of its straight pieces, as one from end to end
  leaves the solid at the bend.
