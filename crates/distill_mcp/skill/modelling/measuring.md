# Measuring

Renders say what a feature is; `measure` says where it is. It answers from the field as the
pipeline leaves it, or as a chosen `step` leaves it, so it sees what earlier steps made:
measure a mirrored model after the mirror step, not the source. Ask for many things in one
call. Each answer gives the `voxel_size` it was measured at: places on the surface are found
to within about one, so smaller differences say nothing.

- **Shape** (`shape: true`): the solid as a whole, in a few lines of numbers. Ask for it
  after each step that adds or moves a part, before rendering:
  - `piece_count` above 1 means a part floats, or that specks are left over; the pieces'
    boxes say which and where. A built-in `remove_crumbs` step removes those under a
    hundredth of the largest, or under another `percent` you set. A larger one may be a part
    to join instead. One piece says that parts touch, not that a joint is strong: measure
    how thick it is. `base` and `center_of_mass` are the largest piece's alone.
  - `space_count` is how many spaces inside have no way out, and `spaces` where they are. A
    closed hollow counts as one until a hole opens it; the tubes of a honeycomb count each.
  - `base` is the rectangle around what it rests on. To stand, a model needs
    `center_of_mass` well inside it, the more so the higher it is; a small one is a round or
    narrow underside, which a flat base cut mends.
  - `levels` are eight cuts from bottom to top, each with the box around it and the parts it
    is in, such as three through a body and an arm on each side. Compare them with what you
    laid out, and with those from before a change to see what else it moved.
  - Its sizes are counted in whole voxels. For a size to better than that, ask an extent.
- **Extents**: the box around the solid within a region. Leave sides out to make slabs:
  `{"min": [null, 0.12, null]}` is everything above y = 0.12, so its box is the head and
  ears; narrow slabs up the model find where a part starts, ends or is widest.
- **Rays**: every place each ray crosses the surface, nearest first, alternating between
  entering the solid and leaving it. The first crossing of a grid of rays straight down is a
  height map, for sitting something on top; a ray from outside towards a feature finds its
  surface to attach to. The distances between crossings are thicknesses: a ray through a
  hollow model crosses four times (into the wall, into the cavity, into the far wall, out),
  and two crossings mean it is solid there; a slot or hole goes through where the ray leaves
  the solid and does not enter it again. Each crossing gives the surface's normal there,
  pointing out of the solid: which way to face a part attached at that point, and the way to
  cast a second ray in to measure a wall, since a ray crossing it at a slant measures it
  thicker. Where the wall's two sides face different ways, as on a curved shell, the ray in
  along the outside's normal can still cross aslant: cast back out from the far side,
  against the normal of the crossing there, to cross it square on.
- **Points**: the distance to the surface, negative inside: whether a point is in the solid,
  how deep, how thick a wall is from its middle.
- **Volume** (`volume: true`): the solid's volume in cubic model units, which is the
  material a print takes. Measure it before and after a hollow step to see what the hollow
  saves, or to check it hollowed at all.
