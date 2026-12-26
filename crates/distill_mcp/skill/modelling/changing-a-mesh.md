# Changing a mesh

## Find its features first

A mesh has no labels: "the back", "the ears", "the base" are found by relating renders to
bounds.

- `render` with `subject: source` from the views you need to learn where its features are.
  `subject: both` later compares the result with it.
- Then pin the features down to coordinates with `measure`: where the ears start, the middle
  to mirror across, the top to sit a loop on. Measure rather than read the mesh file: the
  file is only the source, before any step, and parsing it costs far more than a call.
- A section (`view`) at a known position shows the model's outline there: position runs from
  0 at the grid's low side to 1 at its high side, so a coordinate `c` is at
  `(c - grid.min) / (grid.max - grid.min)`. A section can also tilt to face any `direction`,
  to look along a feature that is not square to an axis, such as a twisted part or a slot
  cut at an angle; position then runs along that direction.

## Two ways to change it

- **Add or remove shapes**: add a ready-made shape and set its `operation`, position and
  size from coordinates you measured. In a script of your own, build the shape from
  `distill::sdf` and combine it with `d` (`op_union`, `op_difference`, their smooth
  versions). Moving and turning the shape uses `distill::space` on the point you evaluate it
  at: `box(rotate(p - centre, axis, angle), size)`, or `upright` to point its top in a
  direction.
- **Change the model itself**: read the input field at a moved point with `sample_sdf(...)`
  from `distill::script`, which mirrors, twists, bends or repeats the model rather than a
  shape. `d` is only the field at `p`; `sample_sdf` reads it anywhere.
