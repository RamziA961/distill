# Glossary

These are the words that have a specific meaning in distill. Add a term when it starts to
mean something specific here, and update its entry when the meaning changes.

## The object

- **Object**: a pipeline and the mesh it starts from, if there is one. An object is opened
  from and saved to a single `.distill` file, which includes its scripts and modules. The
  app has one object open at a time.
- **Source**: what an object starts from before any step runs, which is either a mesh or
  nothing.
- **Blank object**: an object with no mesh. Its steps add the shapes.
- **Work box**: the cube around the origin in which a blank object is modelled. It takes the
  place of a mesh's bounds, so it determines the size of the voxels. Shapes can extend past
  it.
- **Pipeline**: a model's steps, in order.
- **Step**: one change to the whole field, made by a script or by a built-in operation. It
  reads what the previous step wrote and writes the input for the next one. Steps are
  counted from 0.
- **Script**: a WESL file that defines `fn sdf(p, d) -> f32`. The function runs at each
  point `p` and receives `d`, the distance that the previous steps produced there. The
  script's parameters are its `override` declarations.
- **Module**: a named text of parameters and functions that belongs to an object. Its
  scripts import from it, so that several steps can share a size or a formula. This is
  different from the library, which belongs to distill.
- **Value**: the number that a script or a module gives one of its parameters. It is written
  in the script, or in the module that declares the parameter, and nowhere else. A built-in
  step can have values too, which the step holds itself.
- **Ready-made step**: a script that comes with the app and can be added as a step. Its
  values start out suited to the model. This is different from a built-in step, which has no
  script.
- **Built-in step**: a step that does what no script can, because it needs to see more of
  the model than one point. There are two: one measures distances again, and one removes
  crumbs.
- **Library**: the WESL modules that scripts can import (`distill::sdf`, `space`, `noise`,
  `pattern`, `lattice` and `script`).
- **Model**: the shape that the pipeline makes from the source. In the app, it is the open
  object's entity, which holds the mesh, the SDF and the preview.
- **Result**: the output of the last step. The result is what gets drawn, exported and
  measured, unless you choose another step's output to preview or measure.

## The field

- **SDF**, or **field**: the signed distance field. For each point, it gives the distance to
  the nearest surface, which is negative inside the solid. This is the `d` that a script
  receives. The field is sampled on the grid and held on the GPU. `Field` in `distill_core`
  is a copy read back to the CPU for measuring.
- **Grid**: the box of cubic voxels on which an SDF is sampled (`SdfGrid`). It is fitted
  around the mesh and the room its steps need. Nothing is known about the field outside the
  grid.
- **Voxel**: one cube of the grid, which holds the field's value at its centre. Detail finer
  than about two voxels is lost.
- **Resolution**: how many voxels the grid has before room is added, given as the side of a
  cube with the same number of voxels. The default is 512. The voxels are spread over the
  box around the mesh, so a long or flat mesh gets smaller voxels than a round one of the
  same length.
- **Model units**: the mesh's own units. The grid, scripts and measurements all use them,
  and so do exports of a model that has no size. The view scales the model to fit, but this
  does not affect any of them.
- **Size**: how large the model is in reality, if it was set. The object keeps it as the
  length of one model unit, in the unit that the user chose. It is the same in every
  direction. A value with a unit, such as 2 mm, is turned into model units with it.
- **Cell**: a cube of 8³ voxels. A field holds its value at the corners of every cell.
- **Brick**: the individual voxels of one cell, held because the surface is near. Values in
  bricks are exact. Everywhere else, values are interpolated from the corners of the cell.
- **Band**: how far from its surface, inside and outside, a field holds exact values in
  bricks. It covers a few voxels around the surface, or more if the next step reads further.
  Beyond the band, a field holds only the corners of its cells.
- **Brick budget**: the most memory that a field's bricks may take, 256 MiB by default. If a
  mesh or its steps would exceed the budget, the mesh is voxelized with larger voxels. It is
  then called **coarsened**.
- **Whole**, **leaked**: a field is whole when it has every brick it needs. It has leaked
  when its surface comes close to cells that were not given a brick.
- **Steepness**: how much faster a field changes than a true distance does, per voxel width.
  A true distance has a steepness of about 1. Scripts that scale, twist or displace the
  field can increase it, and the preview then takes shorter steps.

## Running the steps

- **Run**: one computation of every step, in order, starting from the voxelized mesh.
- **Settled**: the pipeline is settled when it matches the latest request. Every enabled
  step's current script has compiled or failed to, and the last run has finished. Wait for
  this before you look at the model or measure it.
- **Rough look**: a quick estimate made before the mesh is voxelized. The mesh is voxelized
  only at the corners of cells, over the largest box the grid may take, and the steps run on
  those corners. The outcome shows how far the result reaches, which is used to fit the
  grid, and how far each step reads.
- **Forecast**: a count of the bricks that the steps would need, made before the mesh is
  voxelized. The steps run only at the corners of the grid they would use. The count
  determines how fine the voxels can be.
- **Fitting**: finding the grid that an entity's steps need, with a rough look and a
  forecast, before the mesh is voxelized on it.
- **Reads**: how far from its input's surface, inside and outside, a step uses values that
  affect its result. The rough look measures this distance, and it is raised if a run finds
  that the step reads further.
- **Room**: the space that the grid leaves around the mesh for the result. Before the mesh
  is voxelized, a rough look determines how much is needed. After that, each run checks how
  far the solid extends. If a run finds that the result reaches a side the look missed, that
  side gets the maximum room, once. If the result reaches the side again, it is cut off
  there.

## Looking and driving

- **Preview**: the raymarched drawing of the result, or of the output of a chosen step.
- **Section**: a plane that cuts through the model in the preview to show what is inside,
  such as the wall of a shell. It can be square to an axis or tilted.
- **Command**: one change or action on the object, expressed as data (`Command`).
  `command::run` carries it out, no matter who sends it.
- **Control server**: the part of the app that lets agents and scripts use it. Every window
  has one, on a local socket, which only programs of the same user can reach.
- **MCP server**: the program that an agent's client starts to use distill. It passes what
  the agent asks for on to a window's control server.
