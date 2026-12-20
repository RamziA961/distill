# Architecture

distill turns a mesh into a signed distance field (SDF), runs user shader scripts over it in
sequence, and turns the result back into a mesh.

- **Current:** what the code does today. Update it in the same change that alters the
  architecture, and add a row to [CHANGELOG.md](CHANGELOG.md).
- **Target:** what we are aiming for that the code does not do yet. It is a working
  hypothesis: change it when observation or progress shows a better design.

[EXTENDING.md](EXTENDING.md) says how to add a command, a control-server method, a library
function or a guide, [GLOSSARY.md](GLOSSARY.md) what the terms mean and [CLI.md](CLI.md)
how to use the command line. Keep them current in the same change as the code they
describe. Each module says what it holds in its opening `//!` comment; each part below ends
with where its code is.

## Rules

What the code keeps true. Each is a reason something is done the way it is; change one
only on purpose, and say so in the change log.

- **Every change to the object goes through `command::run`**, as a `Command`, whoever sends
  it. So the editor, the keys, the control server and the MCP server can all do the same
  things, and a new capability is one new command.
- **Clients hold no logic.** The editor only asks for paths and about unsaved changes
  before sending a command; the MCP server only turns tools into control-server calls. A
  gap found through a client is filled in the app.
- **Facts are served, never copied.** What the app can be asked and answers are
  `distill_protocol`'s types, which the app and its clients both compile; the library's
  reference is made from its source. Nothing restates them by hand.
- **The SDF stays on the GPU.** It is voxelized, run through the steps and drawn there,
  and is read back to the CPU only to export or measure.
- **A change reruns every step from the voxelized mesh**, never voxelizing again. Only the
  result is kept, and the previewed step's output; the rest are computed again when read.
- **Sizes are in model units**, the mesh's own, everywhere but the view, which scales the
  model to fit.
- **Steps are counted from 0** in every command, method and answer (their default names,
  "step 1" and on, are for people).
- **Scripts share library functions, not copies.** What steps have in common is a
  documented function in the library that each imports.
- **`distill_protocol` and `distill_mcp` use no Bevy**, and the MCP server reaches the app
  only over HTTP, so a Bevy upgrade touches only `distill` and `distill_bevy`.
- **`distill_core` uses no GPU**, so it is tested on the CPU in CI.

## Current

```mermaid
flowchart LR
    person["Person"] --> editor["Editor"]
    agent["Agent<br/>in an MCP client"] --> mcp["distill_mcp"]
    mcp -->|"HTTP"| server["Control server"]
    subgraph app["distill"]
        editor --> model["Mesh → SDF → steps → model"]
        server --> model
    end
    model <-->|"voxelize, run steps, draw"| gpu["GPU<br/>the SDF lives here"]
    in["OBJ mesh<br/>.distill.ron object"] --> model
    model --> out[".distill.ron object<br/>OBJ, STL, PNG slices"]
```

A person works in the app's editor; an agent works through an MCP client, whose MCP server
calls the app's control server. Both change the same open object: a mesh, turned into an
SDF on the GPU, and the pipeline of steps run over it.

The code is a Cargo workspace of six crates, on Bevy 0.20:

```mermaid
flowchart TD
    app["distill<br/>the app"] --> bevy["distill_bevy<br/>Bevy plugins"]
    bevy --> gpu["distill_gpu<br/>GPU passes, WESL library"]
    bevy --> core["distill_core<br/>geometry, no GPU"]
    gpu --> core
    app --> core
    app --> protocol["distill_protocol<br/>methods and commands"]
    mcp["distill_mcp<br/>MCP server"] --> protocol
    mcp -.->|"HTTP"| app
```

- `distill`: the app. The window, camera and scene, the open object, the editor, exports,
  and with the `remote` feature the control server.
- `crates/distill_bevy`: one Bevy plugin per stage of turning a mesh into a model, each
  giving the model's entity a component; `DistillPlugins` adds them all.
- `crates/distill_gpu`: GPU passes against wgpu (the voxelizer, the script runner, sparse
  fields, reading them back) and the shared WESL modules. The voxelizer and the script
  runner can also work at cells' corners alone, giving no bricks, and `ExtentCheck` finds
  where such a field reaches: the rough look that fits a grid (see *Room*).
- `crates/distill_core`: plain Rust: geometry, the BVH, the grid, meshing, mesh writers and
  questions about a field.
- `crates/distill_protocol`: what the running app can be asked and what it answers, shared
  with its clients, each type with a JSON schema.
- `crates/distill_mcp`: an MCP server that turns the control server into tools. No state.

### From mesh to model

```mermaid
flowchart LR
    mesh["Mesh"] --> vox["Voxelize<br/>into a grid"]
    vox --> pipeline["Pipeline<br/>steps in order"]
    pipeline --> sdf["SdfData<br/>on the GPU"]
    sdf --> preview["Preview<br/>drawn on the GPU"]
    sdf --> readback["Read back to the CPU<br/>when needed"]
```

Each stage is a plugin in `distill_bevy` that gives the model's entity a component:
`BvhPlugin` a `BvhData`, `VoxelizationPlugin` a `VoxelizedSdf`, `PipelinePlugin` the
`SdfData` everything downstream reads, and `PreviewPlugin` the preview.

- **BVH**: `distill_core`'s `Bvh::build` splits the mesh's triangles at the median of the
  longest axis and keeps a dipole per node, for winding numbers, and the mesh's boundary,
  its edges no triangle runs back along, in at most 256 pieces, which bound how fast the
  winding number can change away from the mesh. Meshes it cannot use are logged and
  skipped.
- **Grid**: `SdfGrid::fit` puts a box of cubic voxels around the mesh, as many as a cube
  of the `VoxelResolution` resource's resolution (512 by default) and at most 2,048 along
  any axis, leaving the room the steps need and 4 voxels more on every side. A mesh whose
  bricks (see below) would pass the `BrickBudget` resource, 256 MiB by default, or what
  the GPU's 3D textures hold, is voxelized again at a resolution scaled to fit, as bricks
  go with the square of it, and keeps a `Coarsened` component saying so. A grid is never
  finer than the GPU's largest storage binding holds its coarse grid at
  (`SparseSdf::fits`). While a mesh is voxelized again, its entity keeps only the field
  its preview draws of the old grid's.
- **Room**: a script says how far it can move the surface outward with
  `override reach: f32`, worked out on the CPU from its other parameters
  (`Script::reach`). The room on every side is at least the enabled steps' reach added up,
  less what the grid's margin already holds, in steps of a sixteenth of the mesh's longest
  side; it grows at once and shrinks only once it is two steps more than needed. Before
  the mesh is first voxelized, and whenever the steps change, a rough look finds where
  their result goes (`pipeline/rough.rs`, a render job): the mesh voxelized at cells'
  corners alone (`Voxelizer::voxelize_corners`) over the largest box the grid may take,
  the mesh with twice its longest side on every side, the corners a 32nd of that side
  apart; each step that runs, run there at corners (`StepRunner::run_corners`); and
  `ExtentCheck` reading back the box of the corners inside and of where the surface
  crosses the edges between corners, interpolated. The room waits for it, so the mesh is
  voxelized on a grid that already holds the result, whatever the steps declare: each side
  gets room for that box, and a side whose face the solid reaches is unbounded and cut.
  Meanwhile runs go on on the grid there is. On the example cow the look takes the GPU
  about 12 ms, where voxelizing it takes about 310. It sees only corners, so after each
  run, `distill_gpu`'s `FaceCheck` reads the result's sparse field for its lowest value on each face of the
  grid and the box of its voxels inside the solid, from their sign alone. Room follows the
  solid, not the values around it, which can be steeper or shallower than distances and,
  for a step that reads past the grid's edge or scales its field down, depend on the grid
  itself: a side the solid does not reach gets room set straight to what holds that box,
  up or down, and the grid's margin keeps the surface two voxels clear of the face. A side
  the solid reaches, which the look did not, holds detail finer than its cells: it gets all
  the room a side may have, twice the longest side, at once and once for the same steps. A
  side reached again is unbounded, as under a ground plane: its grown room is given back
  and the face is reported as cut. A part
  wholly outside the grid leaves no voxel inside for room to follow; where the field heads
  below zero within a voxel past a face, extrapolated from the face and the voxel inside
  it, the face is reported in the console rather than grown, as values outside the solid
  can come from the grid itself. A new room voxelizes the mesh again and reruns every
  step.
- **Voxelizing**: `distill_gpu`'s voxelizer samples each point's distance to the closest
  triangle, through the BVH, signed by the generalized winding number, which is right on
  open and self-overlapping meshes. It samples sparsely, in the render world, into buffers
  and textures that exist only on the GPU. It samples the field at the corners of every
  8³ cell, then gives a brick to each cell unless its corners prove that the surface cannot
  come within 3 voxels of it, as their distances bound (`corners_prove_far`, which the
  steps share: the cell's window is split into 3³ boxes, each proved by whichever corner
  is nearest it), and a corner proves that the field's sign cannot change across it: a
  hole leaves a seam where the winding number crosses a half, which can lie far from every
  triangle, so the corner's winding number must sit further from a half than the
  boundary's pieces let it change over the cell. Each corner checks that once, as it is
  sampled, for every cell it bounds. A closed mesh has no boundary, so only distance
  counts. The GPU counts the bricks, and the job waits a frame or so to read
  the count back and make a pool that holds them, or has the mesh voxelized coarser if
  they pass the budget. The result is a `SparseSdf`: the coarse grid, the table and the
  pool, on the GPU, which `sparse.wesl` reads as `SparseField` does on the CPU, and which
  the pipeline's steps read. It samples the corners, then the bricks, each a slab a frame:
  a heavy mesh on a fine grid takes the GPU longer
  than a driver lets one job run before it resets the GPU, so each slab is sized from how
  long the one before took, to about a tenth of a second. Slabs are timed on the GPU, by
  timestamps it writes as each begins and ends, and two are kept in flight so the GPU never
  waits a frame for the next; where it cannot write them, by the wall clock, which can
  count a wait for a frame, so slabs then go one at a time and grow more slowly. Within 3
  voxels of the surface the field holds the exact distance; past that it is a cell's
  corners interpolated, held within a voxel per voxel of the bricks on the cell's faces, as
  a distance must be, so it meets them without a jump.
- **Field textures**: every brick pool holds a half float per voxel, in voxels rather than
  model units: half the memory of 32-bit floats, rounded to nearest by at most 1/2048 of a value, so
  finest near the surface, and in range whatever the mesh's units. Shaders convert at each
  read and write with `sdf_from_texel` and `sdf_to_texel` in `common_types.wesl`, and
  readback converts back to model units, so scripts and `Field` see model units as before.
  Writing half floats from a shader needs the adapter's support and
  `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`, which Bevy asks for by default. At startup
  `check_sdf_format` checks both; without them the app reports why and voxelizes nothing.
- **Pipeline**: the steps run over the voxelized sparse field; see *Pipelines and
  scripts*. Without steps, the SDF is the voxelized field.
- **Reading back**: exports and the control server's measuring read a sparse field back
  as a `SparseField` with `distill_gpu::read_sparse`, which waits for the GPU; the
  editor's measuring uses `start_read_sparse`, which does not. Each reads it through
  `Field`. Any step's result, or the voxelized mesh, can be read: one not kept is computed
  again first, from the voxelized mesh's sparse field, into fields made for the read.
- **Export**: `distill_core` meshes the SDF with naive surface nets (not manifold where a
  cell holds two sheets) and writes OBJ and binary STL. Surface nets read a `Field` and
  visit only the cells of voxels that may hold the surface: of a sparse field, those in
  cells with bricks. Slices are PNGs, one per layer of the grid, filled on every thread,
  each scaled by the range of the values the field is made of.
- **Measure**: `distill_core`'s `Field` answers questions about a field on its grid: its
  value anywhere (interpolated as the scripts' `sample_sdf` reads it), the box around the
  solid within a region, and every place a ray crosses the surface. It reads either one
  value per voxel or a `SparseField`: a coarse grid with a value at each 8³ cell's
  corners, and bricks of fine voxels only in cells near the surface, chosen by sign change
  and by coming within 3 voxels of the surface at the steepness about the cell, far enough
  that normals at the surface read bricks only. Bricks share their far faces with the
  cells after them, so a sample reads one brick. A sparse field gives the dense field's
  values wherever a brick holds them, and elsewhere its cell's corners interpolated, so its
  surface, volume, extent and ray crossings are the dense field's. A cell without a brick
  has one sign throughout, so the sparse field's extent takes such a cell whole and visits
  a cell's voxels only where they could still grow what is found, surface nets skip it, and
  a ray crosses one without sampling it, finding hits one at a time (`Field::hits`) so the
  cursor stops at the first. A field read back from a step that leaked past its bricks
  says so (`SparseField::leaked`), and is read voxel by voxel instead. The CPU builds one from
  a dense field; the voxelizer and the steps build one on the GPU, choosing bricks by
  bounds, which reading back copies a layer of bricks at a time. Surface nets mesh a field
  missing bricks with holes there; reading back refuses a field that is not whole (see
  below), so export, slices and measuring report it rather than read it.

Work done for an entity in the render world goes through `render_jobs`: a kind of work
implements `RenderJob`, saying which component asks for it, what tells a request from one
replacing it, and how to copy it into the render world and record it. Every job whose
inputs are on the GPU is recorded into one command encoder before the frame draws, and
what was submitted comes back to the main world through `JobsDone`. A job may record part
of its work and go on next frame, and can ask for a call once the frame's work is
submitted or once the GPU has done it. Voxelizing, pipeline runs and rough looks are its
kinds.

Code: `crates/distill_bevy/src/bvh.rs`, `crates/distill_bevy/src/voxelization.rs` and
`crates/distill_bevy/src/render_jobs.rs`; the voxelizer in `crates/distill_gpu/src/voxelize.rs`,
sparse fields in `crates/distill_gpu/src/sparse.rs`, and reading a sparse field back into
a `SparseField` in `crates/distill_gpu/src/readback.rs`; the BVH, grid, meshing and `Field`
in `crates/distill_core/src/`; exports in `src/output.rs`.

### Pipelines and scripts

```mermaid
flowchart LR
    object["Open object"] --> pipeline["Pipeline<br/>steps and values"]
    object --> sources["Scripts<br/>one per step"]
    sources --> compile["Compile<br/>keeps the last that worked"]
    compile --> run["Run<br/>every step from the mesh"]
    pipeline --> run
    run --> sdf["SdfData<br/>result and previewed output"]
```

- **Scripts** are Bevy assets: `.distill.wesl` files loaded as text (Bevy's shader loader
  claims plain `.wesl`), compiled whenever they load or change. The last version that
  compiled keeps running past a broken edit, and its error is kept in the `Scripts`
  resource. What a script returns is kept a number the grid can hold: NaN gives way to its
  input, and any value is kept within the grid's diagonal.
- **The library**: scripts import the shared WESL modules of package `distill`:
  `script`, `sdf`, `space` and `noise` (`SCRIPT_MODULES`), beside the host's own.
  `reference` makes what a script author reads of a module from its source: its opening
  comment and each item documented with `///`, without bodies, so `///` marks what a
  script may use. Example scripts are in `assets/scripts`.
- **Pipelines** are `Pipeline` assets: steps in order, each a script with its own values,
  reading what the step before wrote. The open object's steps each hold their script as a
  `ScriptSource` asset in memory. Example `.pipeline.ron` files are in `assets/pipelines`.
- **Runs**: `queue_runs` asks for a run when a step's key (script, compiled revision,
  values) or the previewed step changes, and the `Run` render job records each step that
  runs. Every run starts from the voxelized mesh: a step costs about a millisecond at
  512³, against seconds to voxelize, and a run that reads nothing another left cannot be
  thrown off by one dropped or still on its way. The steps write the result and one
  scratch field in turn, the last into the result, and the previewed step, when it is not
  the last, into a field of its own, new for each step previewed so a field never holds
  two steps' outputs. A pipeline holds two or three fields besides the voxelized mesh,
  however long it is. A step switched off passes its input through; one the GPU refuses
  runs as one that returns its input, and its error is on the entity's `PipelineStatus`.
- **Sparse steps**: fields are `SparseSdf`s, kept in the render world's `SparseFields`,
  each named in the main world by a `FieldHandle`; the render world forgets a field once
  every handle to it is dropped, as a new grid or another step previewed leaves it.
  `distill_gpu`'s `StepRunner` runs a step in passes in one encoder: the script at every
  cell's corners; `choose`, which gives a brick to each cell whose corners lie on both
  sides of the surface, or which no corner proves outside the output's `Band`, at the
  steepness its corners show (each corner's gradient from its three edges) and at least a
  distance's, so a step's bricks follow its own surface, not every step's before it; or
  whose input had one that the input's own corners, against the band the input holds,
  would have proved far, which holds detail too fine for corners, such as noise; the script in those bricks, dispatched indirectly from the
  count; then a check of the faces each brick shares with a cell without one, which gives
  that cell a brick where the band reaches it, in up to six more rounds. No field is written out dense: the preview, the checks
  and reading back all read them sparse. Each step's pool holds at first twice the
  voxelized mesh's bricks, within the budget and the GPU.
- **Bands**: a step reads its input wherever it likes; where the input has no brick, the
  value is its cell's corners interpolated, which can be off by a few voxels. So each
  field holds bricks as far from its surface as the step after it reads, which that
  step's script declares: `depth` inward and `reach` outward, with the band of its own
  output (`Band::read_by`); a script that never reads `d`, as naga's validator tells,
  asks nothing. `queue_runs` works the bands out from the result back, and
  `size_mesh_bands` sets the voxelized mesh's `MeshBand` from them before it is voxelized,
  voxelizing it again when its first step reads further, or more than two cells less far.
  So every step reads exact values in one run.
- **Flags**: each field's counter holds its bricks and `FieldFlags`: overflowed, leaked
  past its bricks after its rounds, and whether it is whole (every brick it needs), which
  the steps after inherit. The run's `BrickTally` copies each step's count and flags as it
  runs. `read_counts` runs it again with room for a quarter more when it ran out, and
  marks each step still leaking on the entity's `PipelineStatus`, which the status reports,
  matching counts to steps by the run's passes, as steps that run nothing are not counted. A field that is not whole or leaked is drawn by marching
  its cells without bricks by their values; one not whole is not read back. The run's
  source, capacity and bands are kept as a `Replay`, so a step's output it did not keep is
  computed again as it was.
- **Resolution follows the bricks**: the latest run's bricks, its mesh's and its steps',
  decide the mesh's resolution, estimating that a band deeper than the surface's grows
  nearly as the cube of the resolution. Past the budget it is voxelized coarser, keeping a
  `Coarsened`; once they would fit at the resolution set, it is voxelized there again.
  That happens once for the same steps, so a mesh that does not fit after all is not
  voxelized back and forth.
- **Steepness**: each run measures how steep every kept field it wrote is, reading its
  sparse field with `distill_gpu`'s `SteepnessCheck`, read back without waiting into
  `SdfData`; the preview shortens its steps by it. Only voxels beside a change of sign
  are measured, which lie in cells with bricks, so the others are passed over by cell: past the band
  about the surface a voxelized mesh is its coarse grid interpolated, which can overstate
  a distance near sharp features and would make the whole field march slowly. Marches
  do not read those values to step: they cross a cell without a brick in one step, without
  sampling it, carrying the sign they had into it, as its values are corners interpolated
  and cost many reads.
- **Settled**: `PipelineStatus` says whether the pipeline has settled: every enabled
  step's script compiled as it stands, the last run asked for done, its fields measured,
  its counts back without asking for another run, and the check of
  its result's faces back without asking for more room. The control server and headless
  mode wait for it before exporting or measuring.

Code: `crates/distill_bevy/src/script.rs` compiles scripts, `crates/distill_bevy/src/pipeline.rs`
holds the asset and the status, `crates/distill_bevy/src/pipeline/run.rs` runs, and
`crates/distill_gpu/src/script.rs` runs one step, its passes in
`crates/distill_gpu/src/shaders/script.wesl` and `step.wesl`. `crates/distill_bevy/src/voxelization/room.rs`
works out the room, and `crates/distill_bevy/src/pipeline/room.rs` keeps it in step with the
pipeline. The library is in `crates/distill_gpu/src/shaders/`, its references made by
`crates/distill_gpu/src/shaders/reference.rs`.

### Preview

The preview raymarches `SdfData::preview`, the result or a chosen step's output, straight
from its sparse field on the GPU; nothing is meshed to draw it.

- **Where**: the preview draws on a proxy cuboid over the grid, a child of the model's
  entity, so it moves with it, stays put when the grid changes and is despawned with it.
- **Reading the field**: the raymarch and section-plane materials bind the field's coarse
  grid, table, pool and sampler themselves (`preview/field_binding.rs`), as Bevy's derive
  binds only images and values; the run hands the main world each field it wrote, and
  `SdfData` keeps them by their `FieldId`. distill_gpu's `sparse.wesl` reads
  them as it does in its own passes: it takes its bindings from `distill::sparse_field`,
  which the app registers its own version of, binding the same names in the material's
  group. `field_sample` looks up a point's cell and takes one linear sample in its brick;
  every span between two voxels lies in one brick, as bricks share their far faces.
- **The raymarcher** sphere-traces the field from the cuboid's back faces, dividing each
  step by the field's steepness, and crosses each cell without a brick in one step, to
  where the ray leaves it, as no surface comes within one. It refines a hit to the field's zero crossing, takes normals
  as the exact gradient of a tricubic B-spline of the field, writes the surface's depth
  and lights it as a `StandardMaterial` extension. Its WESL modules are registered with
  Bevy as `distill_bevy::raymarch::...`: `field`, `march`, `section`, `ray` and `views`,
  one function per view; `raymarcher.frag.wesl` only finds each fragment's ray and calls
  the view's function.
- **Views**: the `PreviewView` resource picks the view: shaded; step count, colouring
  every ray by its samples of the field; thin walls, walking into the solid along the
  normal and colouring the surface where the wall is thinner than `ThinWalls`' threshold;
  or sign, an x-ray shading each ray by how much of it is inside the solid.
- **Section**: the `SectionView` resource puts a plane through every preview, facing any
  direction, and cuts one side away. The raymarcher marches only the part of each ray it
  keeps. The plane is a `SectionPlane`, a child of the cuboid, drawn by its own
  alpha-blended shader through `raymarch::field`, showing the field across it. The editor
  draws handles on it to slide and tilt it.
- **Measuring**: the ruler, the thickness gauge and the key's size and volume work on the
  CPU, through `Field`, on a copy of the previewed field. The copy is read back without
  waiting each time the field changes and the pipeline settles, and another thread works
  out the size and volume; it is kept only while a tool or the section is on.
- **Camera**: an orbit camera, `OrbitCamera`. It starts no drag while something in the
  view has the pointer (`ViewPointerTaken`), as a section handle does.

Code: `crates/distill_bevy/src/preview.rs`, its WESL in `crates/distill_bevy/src/shaders/`;
the section's handles in `src/editor/section_gizmo.rs`; the measuring tools in
`src/editor/measure.rs`, with each tool in `src/editor/measure/`; the camera in
`src/camera.rs`.

### The open object and commands

```mermaid
flowchart LR
    editor["Editor<br/>pipeline window, keys"] --> run["command::run"]
    server["Control server<br/>distill/command"] --> run
    run --> object["Open object<br/>model and pipeline"]
    run --> output["Exports"]
    object <--> file["*.distill.ron<br/>or an OBJ to import"]
```

- **The open object**: the app works on one object at a time, held in the `OpenObject`
  resource: the model entity, its pipeline and the source mesh. An object file is RON text
  holding a format version, the pipeline's steps (name, switch, values and the script's
  whole source) and the source OBJ, with strings written unescaped so scripts and the mesh
  read line by line.
- **Opening or importing** spawns a new model in place of the old, its mesh parsed by
  `bevy_obj` and scaled on screen so its longest side is 2 units, and gives each step a
  `ScriptSource` asset of its own. Changes are unsaved while the steps differ from those
  last opened or saved.
- **Commands**: everything done to the object (open, import, save, export, and each edit
  to its pipeline) is a `Command` from `distill_protocol`. `command::run` is the one place
  each is carried out, answering with an `Outcome` or a `CommandError`. Each kind is a
  system of its own, run with its fields as input.
- **History**: after each command `command::run` notes the steps, with who sent it (the
  user, or a control-server client as the agent); any other change, such as an edit in
  the script editor, is noted at the end of the frame as the user's. Changes to one name,
  value or script by the same hand within two seconds are one change. `Undo` and `Redo`
  are commands that put the steps back, reusing the script assets that already hold each
  text, so only scripts that differ compile again.
- **The editor** (`bevy_egui`, used by the app only): the pipeline window, the script
  panel and a toolbar over the 3D view. Its buttons and the keys send commands as
  messages; dialogs and the unsaved-changes question come before a command is sent. The
  keymap is one table of the app's actions and their keys, and keys and buttons both send
  an `Action` message.
- **Command line**: `clap` reads it. With no command the window opens, adding
  `ObjectWindowPlugin` (file dialogs, the unsaved-changes question, the title, closing the
  window) beside `ObjectPlugin`. With a command, [CLI.md](CLI.md), the app runs without
  winit, the editor or the window's plugin, looped by Bevy's schedule runner: it opens the
  file with a command, waits for the pipeline to settle, and does its job through the
  same commands and `measure` system as the control server.

Code: `src/command.rs` carries out every command; `src/launch.rs` reads the command line
and `src/headless.rs` runs a command without a window; `src/measure.rs` measures the
field; `src/object.rs` holds the open object, `src/object/steps.rs` carries out the step
commands, `src/object/history.rs` keeps the changes for undo and `src/object/file.rs` reads
and writes the file; `src/editor.rs` and `src/keymap.rs` are the editor and the keys.

### Control server and MCP

```mermaid
flowchart LR
    client["MCP client<br/>e.g. Claude Code"] -->|"stdio"| mcp["distill_mcp<br/>tools, resources"]
    mcp -->|"HTTP"| server["Control server<br/>distill/ methods"]
    server --> run["command::run"]
    server --> reads["status, render, view,<br/>measure, library"]
    guides["skill/*.md<br/>modelling guides"] -.->|"built in"| mcp
    protocol["distill_protocol"] -.->|"types, schemas"| mcp
    protocol -.-> server
```

- **The control server** (the `remote` feature) is Bevy's remote protocol on
  localhost:15702 with `distill/` methods beside Bevy's, reading and answering with
  `distill_protocol`'s types: `command` and `action` change things; `status`, `render`,
  `screenshot`, `measure` and `library` read them; `view` and `camera` set how the model is
  shown. The status says where a field is not exact: a step that leaked past its bricks,
  and a grid coarsened to fit the brick budget, with the resolution set and the one used. `distill/render` draws from a camera of its own onto render layers that hold only
  its subject. `scripts/brp` calls a method from the shell.
- **The MCP server** runs over stdio on `rmcp` and tokio, registered in `.mcp.json`. Each
  tool is a call to the control server, run on tokio's blocking threads; its schemas are
  `distill_protocol`'s, so they cannot drift from what the app reads.
- **Waiting**: a command that changes the object answers once the pipeline has settled,
  with the status beside its outcome; exports, renders and measuring wait for it first.
  The MCP server polls the status for that.
- **Resources**: the library's modules at `distill://library/<module>`, read from the app,
  and the modelling guides at `distill://skill/<name>`, written in
  `crates/distill_mcp/skill/` and built into the server, so any MCP client gets them with
  the app running or not. `skill/evals/` holds modelling tasks to test them with.

Code: `src/remote.rs` and its `src/remote/` modules; the types in
`crates/distill_protocol/src/`; the MCP server's tools in `crates/distill_mcp/src/tools.rs`,
its resources in `crates/distill_mcp/src/resources.rs` and its guides in
`crates/distill_mcp/skill/`.

### Tests

Each crate tests what it holds, beside its code or in its `tests/` folder. The tests that
need a GPU are whole test targets, `crates/distill_gpu/tests/gpu/`,
`crates/distill_bevy/tests/headless/` and the app's `tests/headless/`, built only with each
crate's `gpu-tests` feature: `mise run test`, which CI runs, leaves them out, and
`mise run test-gpu` runs them. The app's `tests/headless/` runs its commands as separate
processes, as a script would; its benchmark checks the objects in `assets/benchmark/` with
`distill measure` against what each modelling task asks for.

## Target

```mermaid
flowchart LR
    file["Mesh file<br/>OBJ, glTF"] --> tris["Triangles"] --> bvh["BVH"]
    bvh --> vox["Voxelize<br/>closest distance<br/>winding-number sign"]
    vox --> grid["Sparse SDF on the GPU<br/>coarse grid and bricks<br/>one domain per pipeline"]
    empty["Empty grid<br/>(later)"] -.-> s1
    grid --> s1["Script 1"] --> s2["Script 2"] --> sn["Script n"]
    sn --> mesher["Mesher<br/>surface nets"] --> out["OBJ / STL file"]
    sn --> slicer["Slicer<br/>printer's layer height and pixel pitch<br/>in millimetres"] --> slices["PNG layer stack<br/>for a resin printer"]
    s1 & s2 & sn -.->|"any step"| preview["Raymarch preview"]
```

What the Current does not do yet:

- Meshes also come in as glTF.
- A pipeline can start from an empty grid rather than a mesh.
- A built-in re-distance step can be inserted where a script needs true distances.
- The slicer samples the result at the printer's layers and pixels, not at the grid's
  voxels, so model units need a scale in millimetres.
