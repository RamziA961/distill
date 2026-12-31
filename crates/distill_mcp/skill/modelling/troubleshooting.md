# When something looks wrong

- **Inside-out or stray parts after importing**: render with `view` `mode: sign`. Red marks
  rays that meet the inside at the grid's edge, which should be outside: the mesh has holes
  the sign test could not close. Specks or slabs shown away from the model are stray inside
  regions, which a built-in `remove_crumbs` step removes if they are small.
- **Nothing changes, and `outdated` is true in the status**: a step is broken, so renders
  and measurements still show the model from when all steps last worked. The step has a
  `compile_error` or a `step_error`. Fix it or switch it off before you judge any other
  change.
- **Compile error**: the answer gives the line; the usual causes are a missing import, a
  misspelt name, or mixing integers and floats (`let n = 3;` is an `i32`, so `n * p.x`
  fails: write `3.0`).
- **A module does not compile** (`failing_modules`): every step that uses it is broken too.
  Fix the module, not the steps.
- **Step error naming a parameter**: its `override` has no value; give it one with
  `set_value`.
- **`set_value` is refused**: the name is not an `override` in the script (the status lists
  each step's parameters, and those of each module), or its value is a formula, which only
  `set_script` or `set_module` changes.
- **The result vanished or is everything**: a sign is flipped, usually an `op_difference`
  with its arguments swapped or a plane whose normal points the wrong way.
- **A wall has holes or a detail is missing**: thinner than two voxels; thicken it.
- **Uneven wall or offset**: a distortion runs before it; move the step earlier.
- **Cut off at a side** (`cut` in the status): the model goes on past the most room that the
  grid can have there. That is as it should be for a shape with no end, such as a ground
  plane; intersect it with a box to bound it. Otherwise move or grow the model less.
- **A part may be missing past a side** (`parts_may_be_missing_past`): something seems to
  lie just outside the grid, so it is not in renders, measurements or exports. Check that
  everything you added is there, and move what is missing closer to the model or connect it.
  Only parts within about a voxel of the grid are noticed, so one further out can be missing
  without a warning.
- **Less detail than set** (`coarsened`): the model takes more memory than it may, so its
  voxels are larger. A smaller surface, or fewer thick shells and large offsets, brings the
  detail back.
- **A step may have holes** (`leaked`): its surface lies further from its input's surface
  than the field holds exact values, in detail finer than the field's cells, such as a thin
  cut or rod far from the model. There it can sit off by a voxel or more or break up, and
  measurements of it are approximate. Make the detail thicker.
- To find which step is to blame, `preview` the steps one by one or switch one off, or
  `measure` with `step` to compare what each one leaves.
