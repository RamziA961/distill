# Glossary

The words distill uses with a meaning of their own. Add a term when one starts meaning
something specific here, and change it when its meaning does.

- **SDF**, or **field**: the signed distance field: at each point, the distance to the
  nearest surface, negative inside the solid; the `d` a script receives. It is sampled on
  the grid and held in a 3D texture on the GPU; `distill_core`'s `Field` is one read back to
  the CPU, for measuring.
- **Grid**: the box of cubic voxels an SDF is sampled on (`SdfGrid`), fitted around the
  mesh and the room its steps need. Everything outside it is unknown.
- **Reach**: how far a step can move its input's surface outward, in model units, which a
  script states with `override reach: f32`. Its input holds exact values that far outside
  its surface, and the grid leaves at least the steps' reach, added up, as room on every
  side, less what its margin already holds.
- **Room**: what the grid leaves around the mesh for the result: as far as a rough look
  finds the result goes, before the mesh is voxelized, then as far as each run finds its
  solid goes. A side a run finds the result reaching, which the look missed, gets all the
  room a side may have, once; reached again, it is cut.
- **Rough look**: the mesh voxelized at cells' corners alone over the largest box the grid
  may take, the steps run there at corners, and where the result reaches read back from
  them, to fit the grid before voxelizing the mesh.
- **Depth**: how far inside its surface a step reads `d`, in model units, which a script
  states with `override depth: f32`, as a shell does its wall's thickness.
- **Band**: how far from its surface a field holds its values in bricks, exact, inside and
  outside: a few voxels about the surface, and as far again as the step after it reads,
  which its depth and reach say. Past it, a field holds only its cells' corners.
- **Steepness**: how much faster a field changes than a distance does, per voxel width.
  About 1 for a true distance; a script that scales, twists or displaces the field can make
  it more, and the preview then takes shorter steps.
- **Voxel**: one cell of the grid, holding the field's value at its centre. Detail finer
  than about two voxels is lost.
- **Resolution**: the side of a cube with as many voxels as the grid, 512 by default; the
  grid spends them on the box around the mesh, so a long or flat mesh gets smaller voxels
  than a round one of the same length.
- **Model units**: the mesh's own units, in which the grid, scripts, measurements and
  exports all work. The view scales the model to fit, which changes none of them.
- **Source**: the mesh an object starts from, before any step.
- **Step**: one script with its own values, run over the whole field; it reads what the
  step before left and writes the next. Steps are counted from 0.
- **Script**: a WESL file defining `fn sdf(p, d) -> f32`, run at each point `p` with the
  distance `d` the steps before left there. Its parameters are `override` declarations.
- **Value**: a step's setting for one of its script's parameters.
- **Pipeline**: a model's steps, in order.
- **Result**: what the last step leaves: what is drawn, exported and measured, unless a
  step's output is chosen instead to preview or to measure.
- **Preview**: the raymarched drawing of the result, or of a chosen step's output.
- **Section**: a plane through the model, square to an axis or tilted, cutting the preview
  so its inside shows, such as a shell's wall.
- **Object**: a mesh and its pipeline, opened from and saved to one `.distill.ron` file,
  scripts included. The app has one open at a time.
- **Model**: the shape the pipeline makes of the source; in the app, the open object's
  entity, holding its mesh, SDF and preview.
- **Settled**: the pipeline is what was last asked for: every enabled step's script
  compiled as it stands and the last run done. Look and measure once it is.
- **Command**: one thing done to the object, as data (`Command`), carried out by
  `command::run` whoever sends it.
- **Control server**: the app's `distill/` methods on localhost (the `remote` feature).
- **Library**: the WESL modules scripts import (`distill::sdf`, `space`, `noise`, `script`).
