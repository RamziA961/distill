# Glossary

The words distill uses with a meaning of their own. Add a term when one starts meaning
something specific here, and change it when its meaning does.

## The object

- **Object**: a mesh, or none, and its pipeline, opened from and saved to one `.distill`
  file, scripts included. The app has one open at a time.
- **Source**: what an object starts from, before any step: a mesh, or nothing.
- **Blank object**: one with no mesh, whose steps add its shapes.
- **Work box**: the cube about the origin a blank object is worked on in. It stands in for a
  mesh's bounds, so it sets the voxels' size; shapes can reach past it.
- **Pipeline**: a model's steps, in order.
- **Step**: one script with its own values, run over the whole field; it reads what the step
  before left and writes the next. Steps are counted from 0.
- **Script**: a WESL file defining `fn sdf(p, d) -> f32`, run at each point `p` with the
  distance `d` the steps before left there. Its parameters are `override` declarations.
- **Value**: a step's setting for one of its script's parameters.
- **Ready-made step**: a script that comes with the app, to add as a step, whose values
  start at ones that suit the model. Not to be confused with a step built in, which has no
  script.
- **Library**: the WESL modules scripts import (`distill::sdf`, `space`, `noise`, `pattern`,
  `script`).
- **Model**: the shape the pipeline makes of the source; in the app, the open object's
  entity, holding its mesh, SDF and preview.
- **Result**: what the last step leaves: what is drawn, exported and measured, unless a
  step's output is chosen instead to preview or to measure.

## The field

- **SDF**, or **field**: the signed distance field: at each point, the distance to the
  nearest surface, negative inside the solid; the `d` a script receives. It is sampled on
  the grid and held on the GPU; `distill_core`'s `Field` is one read back to the CPU, for
  measuring.
- **Grid**: the box of cubic voxels an SDF is sampled on (`SdfGrid`), fitted around the mesh
  and the room its steps need. Everything outside it is unknown.
- **Voxel**: one cube of the grid, holding the field's value at its centre. Detail finer
  than about two voxels is lost.
- **Resolution**: the side of a cube with as many voxels as the grid has before its room,
  512 by default. They are spent on the box around the mesh, so a long or flat mesh gets
  smaller voxels than a round one of the same length.
- **Model units**: the mesh's own units, in which the grid, scripts, measurements and
  exports all work. The view scales the model to fit, which changes none of them.
- **Cell**: a cube of 8³ voxels. A field holds its value at every cell's corners.
- **Brick**: the voxels of one cell, held finely because the surface is near. What a field
  holds in bricks is exact; elsewhere it is a cell's corners interpolated.
- **Band**: how far from its surface a field holds its values in bricks, exact, inside and
  outside: a few voxels about the surface, and as far again as the step after it reads. Past
  it, a field holds only its cells' corners.
- **Brick budget**: the most memory a field's bricks may take, 256 MiB by default. A mesh
  that would pass it, or whose steps would, is voxelized coarser: it is **coarsened**.
- **Whole**, **leaked**: a field is whole when it has every brick it needs, and has leaked
  when its surface comes near cells it gave none.
- **Steepness**: how much faster a field changes than a distance does, per voxel width.
  About 1 for a true distance; a script that scales, twists or displaces the field can make
  it more, and the preview then takes shorter steps.

## Running the steps

- **Run**: every step computed once, in order, from the voxelized mesh.
- **Settled**: the pipeline is what was last asked for: every enabled step's script compiled
  as it stands and the last run done. Look and measure once it is.
- **Rough look**: the mesh voxelized at cells' corners alone over the largest box the grid
  may take, the steps run there at corners, and where the result reaches read back from
  them, to fit the grid before voxelizing the mesh and measure how far each step reads.
- **Forecast**: the steps run at the corners of the grid they would run on, to count the
  bricks they would take before the mesh is voxelized, and so how fine it can be.
- **Fitting**: finding the grid an entity's steps need, by a rough look and a forecast,
  before the mesh is voxelized on it.
- **Reads**: how far from its input's surface a step reads, inside and outside, where its
  result depends on what it reads: measured by the rough look, and raised by any run that
  finds its step reading further.
- **Room**: what the grid leaves around the mesh for the result: as far as a rough look
  finds the result goes, before the mesh is voxelized, then as far as each run finds its
  solid goes. A side a run finds the result reaching, which the look missed, gets all the
  room a side may have, once; reached again, it is cut.

## Looking and driving

- **Preview**: the raymarched drawing of the result, or of a chosen step's output.
- **Section**: a plane through the model, square to an axis or tilted, cutting the preview
  so its inside shows, such as a shell's wall.
- **Command**: one thing done to the object, as data (`Command`), carried out by
  `command::run` whoever sends it.
- **Control server**: the app's `distill/` methods on localhost (the `remote` feature).
