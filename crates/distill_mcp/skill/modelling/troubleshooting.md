# When something looks wrong

- **Inside-out or stray parts after importing**: render with `view` `mode: sign`. Red marks
  rays that meet the inside at the grid's edge, which should be outside: the mesh has holes
  the sign test could not close. Specks or slabs shown away from the model are stray inside
  regions, which a built-in `remove_crumbs` step removes if they are small.
- **Compile error**: the answer gives the line; the usual causes are a missing import, a
  misspelt name, or mixing integers and floats (`let n = 3;` is an `i32`, so `n * p.x`
  fails: write `3.0`).
- **Step error naming a parameter**: its `override` has no value; give it one with
  `set_value`.
- **`set_value` is refused**: the name is not an `override` in the script (the status lists
  each step's parameters), or its value is a formula, which only `set_script` changes.
- **The result vanished or is everything**: a sign is flipped, usually an `op_difference`
  with its arguments swapped or a plane whose normal points the wrong way.
- **A wall has holes or a detail is missing**: thinner than two voxels; thicken it.
- **Uneven wall or offset**: a distortion runs before it; move the step earlier.
- **Cut off flat at a side**: the model left the grid; move or grow it less.
- **A step is `leaked` in the status**: its surface lies further from its input's surface
  than the field holds exact values, in detail finer than the field's cells, such as a thin
  cut or rod far from the model. There it can sit off by a voxel or more or break up, and
  measurements of it are approximate. Make the detail thicker.
- To find which step is to blame, `preview` the steps one by one or switch one off, or
  `measure` with `step` to compare what each one leaves.
