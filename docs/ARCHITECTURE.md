# Architecture

distill turns a mesh into a signed distance field (SDF), runs user shader scripts over it in
sequence, and turns the result back into a mesh.

This file holds two views:

- **Current:** what the code does today. Update it in the same change that alters the
  architecture, and add a row to the [change log](#change-log).
- **Target:** what we are aiming for. It is a working hypothesis: change it when observation
  or progress shows a better design, and record why in the change log.

Beside it: [EXTENDING.md](EXTENDING.md), how to add a command, a control-server method, a
library function or a guide; [GLOSSARY.md](GLOSSARY.md), what the terms mean;
[CLI.md](CLI.md), the command line, for those who use it. Keep them all
current in the same change as the code they describe. Each module says what it holds in its
opening `//!` comment; each part below ends with where its code is.

## Rules

What the code keeps true. Each is a reason something is done the way it is; change one
only on purpose, here and in the change log.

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
- **A change reruns from the first step that changed**, never voxelizing again, and every
  step's result is kept.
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
SDF on the GPU, and the pipeline of steps run over it. The SDF stays on the GPU, where the
preview draws it, and comes back to the CPU only to be exported or measured. Each part below
zooms into one piece of this, with a small diagram of what talks to what and the details in
the text under it.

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
- `crates/distill_gpu`: GPU passes against wgpu (the voxelizer, the script runner, reading a
  texture back) and the shared WESL modules.
- `crates/distill_core`: plain Rust: geometry, the BVH, the grid, meshing, mesh writers and
  questions about a field. Tested on the CPU in CI.
- `crates/distill_protocol`: what the running app can be asked and what it answers, shared
  with its clients, each type with a JSON schema. No Bevy.
- `crates/distill_mcp`: an MCP server that turns the control server into tools. No state,
  no Bevy.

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

- **BVH**: voxelizing first builds a BVH over the mesh's triangles. `distill_core`'s
  `Bvh::build` splits at the median of the longest axis and keeps
  a dipole per node, for winding numbers. Meshes it cannot use are logged and skipped.
- **Grid**: `SdfGrid::fit` puts a box of cubic voxels around the mesh, as many as a cube
  of the `VoxelResolution` resource's resolution (256 by default) and at most 2,048 along
  any axis, leaving the `GridRoom` the steps need and 4 voxels more on every side. Each
  axis has its own count of voxels, so a long or flat mesh gets smaller voxels than in a
  cube around its longest side. The grid, scripts and exports work in the mesh's own
  units.
- **Room**: a script says how far it can move the surface outward with
  `override reach: f32`, worked out on the CPU from its other parameters
  (`Script::reach`). The room on every side is the enabled steps' reach added up, less
  what the grid's margin holds without any room, in steps of a sixteenth of the mesh's
  longest side; it grows at once and shrinks only once it is two steps more than needed,
  so a dragged value rarely voxelizes the mesh again. After each run, `distill_gpu`'s
  `FaceCheck` finds the result's lowest value on each face of the grid and the box of its
  voxels within two voxels of its surface or inside it (`NEAR_VOXELS`). A side the result
  comes within two voxels of has the room grown on it doubled, from a quarter of the
  longest side up to twice it; once the result is clear, grown room is cut back to what
  holds that box, so a script caught halfway through an edit does not leave the grid
  large. Holding the box of what a face would count as near, rather than of the solid
  alone, keeps the cut room clear by the same measure that grows it, so the two never
  undo each other. A side still reached with all
  its room is unbounded, as under a ground plane: its grown room is given back and the
  face is reported as cut, until the result leaves it or new steps reach it differently.
  That catches steps that turn or move the model without saying how far. A new room
  voxelizes the mesh again on a new grid, and every step reruns.
- **Voxelizing**: `distill_gpu`'s voxelizer writes each voxel's distance to the closest
  triangle, through the BVH, signed by the generalized winding number, which is right on
  open and self-overlapping meshes. It runs in the render world into a 3D texture that
  exists only on the GPU.
- **Pipeline**: the steps run over the voxelized texture; see *Pipelines and scripts*.
  Without a pipeline or without steps, the SDF is the voxelized texture.
- **Reading back**: the SDF reaches the CPU only when something reads it back: exports
  and the control server's measuring with `distill_gpu::read_sdf`, which waits for the GPU,
  and the editor's measuring with `start_read_sdf`, which does not. `SdfData` reads back the
  result, the voxelized mesh or any step's result, as the last run left them.
- **Export**: `distill_core` meshes the SDF with naive surface nets (one vertex per cell
  the surface crosses; not manifold where a cell holds two sheets) and writes OBJ and
  binary STL, one of each per model in a new `temp/export-NNN`. Slices are PNGs, one per
  layer of the grid.
- **Measure**: `distill_core`'s `Field` answers questions about a field on its grid: its
  value anywhere (interpolated as the scripts' `sample_sdf` reads it), the box around the
  solid within a region, and every place a ray crosses the surface.

Work done for an entity in the render world goes through one mechanism, `render_jobs`: a
kind of work implements `RenderJob`, saying which component asks for it, what key tells a
request from one replacing it, how to copy it into the render world and how to record it.
Shared systems extract each request once, record every job whose inputs are on the GPU
into one command encoder before the frame draws, and send what was submitted back to the
main world, which takes it from `JobsDone`. Voxelizing and pipeline runs are its two kinds.

Code: `crates/distill_bevy/src/bvh.rs`, `crates/distill_bevy/src/voxelization.rs` and
`crates/distill_bevy/src/render_jobs.rs`; the voxelizer in `crates/distill_gpu/src/voxelize.rs`
and reading back in `crates/distill_gpu/src/readback.rs`; the BVH, grid, meshing and `Field`
in `crates/distill_core/src/`; exports in `src/output.rs`.

### Pipelines and scripts

```mermaid
flowchart LR
    object["Open object"] --> pipeline["Pipeline<br/>steps and values"]
    object --> sources["Scripts<br/>one per step"]
    sources --> compile["Compile<br/>keeps the last that worked"]
    compile --> run["Run<br/>from the first changed step"]
    pipeline --> run
    run --> sdf["SdfData<br/>each step's result"]
```

- **Scripts** are Bevy assets: `.distill.wesl` files loaded as text (Bevy's shader loader
  claims plain `.wesl`), compiled whenever they load or change. A script is a WESL
  `fn sdf(p, d) -> f32`; its `override` declarations are its parameters, set by name. The
  last version that compiled keeps running past a broken edit, and its error is kept in
  the `Scripts` resource. The app reloads changed files in developer builds. What a
  script returns is written as a number the grid can hold: NaN gives way to its input,
  and any value is kept within the grid's diagonal.
- **The library**: scripts import the shared WESL modules of package `distill`; for
  scripts, `script`, `sdf`, `space` and `noise` (`SCRIPT_MODULES`), beside the host's
  `common_types`, `distance_fns` and `util_fns`. `reference` makes what a script author
  reads of a module from its source: its opening comment and each item documented with
  `///`, signature and docs without bodies, so `///` marks what a script may use. Example
  scripts are in `assets/scripts`.
- **Pipelines** are `Pipeline` assets: steps in order, each a script with its own values,
  reading what the step before wrote. The open object holds its own, each step's script a
  `ScriptSource` asset in memory (see *The open object and commands*). Example
  `.pipeline.ron` files in `assets/pipelines`, whose loader loads their scripts, load the
  same way.
- **Runs**: `queue_runs` works out where a run starts, and the `Run` render job records one
  pass per step from there. Each step has a key (script, compiled revision, values); a
  change reruns from the first step whose key differs, in one command encoder, voxelizing
  again only if the room changed. Every step that runs writes its own texture and keeps it. A step
  switched off, or one that cannot run (values its script refuses, a script that never
  compiled, failed to load or was removed), passes its input through, and its error is on
  the entity's `PipelineStatus`.
- **Steepness**: each run measures every image it wrote with `distill_gpu`'s
  `SteepnessCheck`: the most the field changes per voxel width, the larger of the biggest
  change between neighbouring voxels along an axis and the length of its gradient by
  central differences, about 1 for a true distance. It is read back without waiting, and
  `SdfData` holds it for the result and for the field the preview draws. From the moment
  a run is asked to write an image, the preview marches it as `MAX_MARCH_STEEPNESS` until
  a measure of that run's output is back (or for good, if the measure cannot be read), so
  it never marches a field by another field's measure, even while a dragged value
  replaces each run before it lands. Runs are numbered, and a measure counts only for
  the run that last wrote its image. The status keeps reporting the last measure meanwhile.
- **Settled**: `PipelineStatus` also says whether the pipeline has settled: every enabled
  step's script compiled as it stands, the last run asked for done, its images measured,
  and the check of its result's faces back without asking for more room.

Code: `crates/distill_bevy/src/script.rs` compiles scripts, `crates/distill_bevy/src/pipeline.rs`
holds the asset and the status, `crates/distill_bevy/src/pipeline/run.rs` runs, and
`crates/distill_gpu/src/script.rs` runs one step. `crates/distill_bevy/src/voxelization/room.rs`
works out the room, and `crates/distill_bevy/src/pipeline/room.rs` keeps it in step with the
pipeline. The library is in
`crates/distill_gpu/src/shaders/`, its references made by
`crates/distill_gpu/src/shaders/reference.rs`.

### Preview

The preview raymarches `SdfData::preview`, the result or a chosen step's output, straight
from its texture on the GPU; nothing is meshed to draw it.

- **Where**: the preview draws on a proxy cuboid over the grid, a child of the mesh's
  entity where the mesh is, so it moves, turns and scales with the mesh, stays put when
  the grid changes, and is despawned with it. It is shown even when the mesh's entity is
  hidden, and casts no shadow.
- **The raymarcher** sphere-traces the field from the cuboid's back faces, dividing each
  step by how steep the field is (from 1 up to `MAX_MARCH_STEEPNESS`), with enough steps
  to cross the grid's diagonal at the smallest step, refines a hit
  to the field's zero crossing, takes normals as the exact gradient of a tricubic B-spline
  of the field (24 linear samples), writes the surface's depth and lights it as a
  `StandardMaterial` extension. Its WESL modules
  are registered with Bevy as `distill_bevy::raymarch::...`: `field` (the texture and grid,
  sampling and normals), `march`, `section`, `ray` (the fragment's ray and how a view
  writes its colour and depth) and `views`, one function per view; `raymarcher.frag.wesl`
  only finds each fragment's ray and calls the view's function. The shared `distill::` modules are registered the same way.
- **Views**: the `PreviewView` resource draws the model shaded, as a step-count view,
  colouring every ray through the grid by its samples of the field, misses included, or as
  a thin-wall view. That one walks into the solid from each point it draws, along the
  surface's normal, and colours the surface where the wall is thinner than `ThinWalls`'
  threshold, in model units, which a model opens with at four voxels. The sign view is an
  x-ray: it marches every ray through the grid in steps of the field's magnitude, within
  which the sign cannot change, adds up the length inside the solid, splitting each step
  that crosses the surface where the field interpolates to zero, and shades the ray by
  it, red if the field is inside where the ray enters or leaves the grid.
- **Section**: the `SectionView` resource puts a plane through every preview, cutting one
  side away. It faces any direction in the model's space, square to an axis or tilted,
  and its position runs from 0 where it first touches the grid to 1 where it last does.
  The raymarcher learns only the half-space and marches the part of each ray it keeps.
  The plane is a `SectionPlane`, a child of the cuboid, drawn by its own alpha-blended
  shader through `raymarch::field`: the field where the plane crosses the grid, opaque
  inside the solid and see-through outside, with contour lines and a line on the surface.
  The plane's square is the grid's diagonal across, so it covers the grid however it is
  tilted, and the shader draws only the part inside the grid.
- **Section handles**: the editor draws handles on each plane, over the model: an arrow
  from its centre towards the side cut away, which a drag slides along the way the plane
  faces, and two rings about the plane's own axes, which a drag turns to tilt it about
  its centre. The toolbar's axis buttons turn it square to an axis again.
- **Measuring**: one tool at a time, picked in the toolbar. The ruler marks the point on
  the surface under the cursor with its coordinates; a click places a point, and two are
  joined by a line labelled with their distance and its X, Y and Z parts; with Shift held
  the line keeps to the axis it is furthest along. The gauge draws
  a line square to the surface under the cursor, and labels the point with the wall's
  thickness there, the gap from it out to the next solid and the gap beyond it, such as a
  hollow's; a click
  keeps it, read again as the model changes. On a section's cut face its line lies in the
  plane, across the wall the cut shows. Both work in model units on the surface the preview
  draws, past the part the section cuts away, on the CPU: `Field`'s rays and normals
  through a copy of the previewed field. The key below the view shows the model's size and
  volume, worked out from the same copy. The field is read back each time it changes and the
  pipeline settles, without waiting for the GPU: the copy is checked for each frame, and
  another thread takes the values out of it and works out the size and volume. While the
  section is on, `Field` finds the rectangle around the solid it cuts, drawn on the plane
  and sized in the key. The copy is kept only while a tool or the section is on.
- **Camera**: an orbit camera; left-drag orbits, right- or middle-drag pans, the wheel
  zooms to the cursor. It starts no drag while something in the view has the pointer
  (`ViewPointerTaken`), as the section's handles and the ruler's ends do when the pointer
  is on one. The
  editor's toolbar sets the view, the section and fixed camera views.

Code: `crates/distill_bevy/src/preview.rs`, its WESL in `crates/distill_bevy/src/shaders/`;
the section's handles in `src/editor/section_gizmo.rs`; the measuring tools in `src/editor/measure.rs`, with each tool in `src/editor/measure/`; the camera in `src/camera.rs`.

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
  `bevy_obj` and scaled on screen so its longest side is 2 units, its middle on the origin, and gives each step a
  `ScriptSource` asset of its own that lives only in memory. Saving writes the steps back
  from those assets, after putting in edits still settling in the editor. Changes are
  unsaved while the steps differ from those last opened or saved; opening, importing and
  closing the window ask first.
- **Commands**: everything done to the object (open, import, save, export, and each edit
  to its pipeline) is a `Command` (from `distill_protocol`), data that says all it needs.
  `command::run` is the one place each is carried out, answering with an `Outcome` or a
  `CommandError`. Each kind is a system of its own, run with its fields as input: the file
  and step commands in the object module, the exports in the output module.
- **History**: after each command `command::run` notes the steps, as `StepFile`s like the
  unsaved check, with who sent it (the user, or a control-server client as the agent);
  a change already made is noted as the user's before a command runs; and any other
  change, such as a settled edit in the script editor, is noted at the end of a frame in
  which the pipeline or a script changed, as the user's. Changes are found by comparing
  with the steps last noted, and a run of changes to one name, value or script by the same
  hand within two seconds is one change, described from where it started.
  `Undo` and `Redo` are commands: they put the steps back in place, reusing the script
  assets that already hold each text, so only scripts that differ compile again. Opening
  or importing starts the record again. The pipeline window lists the changes, marking
  the agent's, and goes back or forward to any of them.
- **The editor** (`bevy_egui`, used by the app only): a pipeline window that adds steps
  with new blank scripts, removes, moves, renames, switches off and previews them, and
  holds the file buttons; a script panel that edits the selected step's script live; and
  a toolbar over the 3D view. Its buttons and the keys send commands as messages, run once
  a frame, with failures shown as an error. Dialogs and the unsaved-changes question come
  before a command is sent; file dialogs run on the IO task pool and are polled each
  frame. The keymap is one table of the app's actions and their keys; keys and buttons
  both send an `Action` message.
- **Command line**: `clap` reads it. With no command the window opens, on the file named
  if any; the window adds `ObjectWindowPlugin`, which holds the file dialogs, the
  unsaved-changes question, the title and closing the window, beside `ObjectPlugin`.
- **Headless run** (`distill COMMAND FILE … [--timeout SECONDS]`, used as
  [CLI.md](CLI.md) describes): each subcommand is
  carried out without a window, by the app's plugins without winit, the editor or the
  window's object plugin, looped by Bevy's schedule runner. Every subcommand opens the file
  with a command, waits for every pipeline to settle (300 s, or `--timeout`), and fails
  with exit code 1 if the pipeline or a step that is on did not compile or run; then it
  carries out its own work and exits with 0. Bad arguments exit with 2.
  - `distill export FILE DIR [--name NAME] [--slices KIND]` runs the export commands into
    a hidden folder beside `DIR` and moves the files in once every export is done, so an
    export that fails partway leaves nothing; it prints each mesh file and the slices'
    folder on stdout.
  - `distill measure FILE [--volume] [--step N] [--point X,Y,Z]… [--ray ORIGIN DIRECTION]…
    [--extent REGION]…` builds the request `distill/measure` takes from its flags, a region
    being `all` or ranges per axis (`y=0.12..`), and prints the answer as one line of JSON,
    measured by the same `measure` system.

Code: `src/command.rs` carries out every command; `src/launch.rs` reads the command line
and `src/headless.rs` is the headless run; `src/measure.rs` measures the field, for the
headless run and the control server; `src/object.rs` holds the open object,
`src/object/steps.rs` carries out the step commands, `src/object/history.rs` keeps the
changes for undo and `src/object/file.rs` reads and writes the file; `src/editor.rs` and `src/keymap.rs` are the editor and the keys.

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
  `distill_protocol`'s types. `scripts/brp` calls one from the shell.
  - `distill/command` carries out a `Command`; `distill/action` takes a keymap action.
  - `distill/status`: the object, the model's bounds and grid in model units, each step's
    parameters, defaults and values (and its script when asked), its errors, and whether
    the pipeline has settled.
  - `distill/render` draws the result, the source or both from a camera of its own into an
    image, framed on them; the source and the result each also draw on a render layer of
    their own, so a render sees only its subject. `distill/screenshot` writes the window.
  - `distill/view` sets the preview's view and section, square to an axis or facing any
    direction; `distill/camera` moves the camera.
  - `distill/measure` reads the result's field, or a chosen step's, back from the GPU and
    answers a batch of extents, rays (each crossing with the surface's normal there) and
    points, and the solid's volume, with `Field`. It
    is the `measure` system in `src/measure.rs`, which `distill measure` runs too.
  - `distill/library` serves the script modules' references, made from `distill_gpu`'s own
    sources.
- **The MCP server** runs over stdio on `rmcp` and tokio, registered in `.mcp.json`. Each
  tool (`status`, `render`, `screenshot`, `view`, `measure`, `camera`, and one per
  command) is a call to the control server, over a few lines of blocking HTTP run on
  tokio's blocking threads; renders and screenshots come back as images. Its tool schemas
  are `distill_protocol`'s, so they cannot drift from what the app reads.
- **Waiting**: a command that changes the object answers once the pipeline has settled,
  with the status beside its outcome; exports, renders and measuring wait for it first.
  The MCP server polls the status for that.
- **Resources**: the library's modules at `distill://library/<module>`, read from the app,
  and the modelling guides at `distill://skill/<name>`: the judgement no tool or
  reference gives (planning a pipeline, ordering steps, choosing sizes, measuring,
  recipes), written in `crates/distill_mcp/skill/` and built into the server, so any MCP
  client gets them with the app running or not. `skill/evals/` holds modelling tasks to
  test them with.

Code: `src/remote.rs` and its `src/remote/` modules; the types in
`crates/distill_protocol/src/`; the MCP server's tools in `crates/distill_mcp/src/tools.rs`,
its resources in `crates/distill_mcp/src/resources.rs` and its guides in
`crates/distill_mcp/skill/`.

### Tests

Each crate tests what it holds, beside its code or in its `tests/` folder. Tests that need a
GPU (`distill_gpu`'s, and `distill_bevy`'s headless tests, which run its plugins without a
window and draw into images, and the app's `tests/headless/`) are whole test targets built
only with each crate's `gpu-tests` feature. `mise run test` leaves it out, as CI does, and
`mise run test-gpu` runs them; without a GPU they fail rather than pass untested.

The app's `tests/headless/` runs its commands as a script would, as separate processes. Its
benchmark runs a reference pipeline for each modelling task, the objects in
`assets/benchmark/` (hollow the bunny with a given wall, a vase from a cylinder, a fillet
between a post and a plate, studs embossed on a plate), with `distill measure`, and checks
the field against what the task asks for: the wall's thickness along the normal a crossing gives,
volumes and surface positions worked out by hand, and the same pipeline with one value
changed. A test on the CPU, in CI, checks that the objects open and their scripts compile.

## Target

### Data flow

```mermaid
flowchart LR
    file["Mesh file<br/>OBJ, glTF"] --> tris["Triangles"] --> bvh["BVH"]
    bvh --> vox["Voxelize<br/>closest distance<br/>winding-number sign"]
    vox --> grid["SDF grid<br/>3D texture on GPU<br/>one domain per pipeline"]
    empty["Empty grid<br/>(later)"] -.-> s1
    grid --> s1["Script 1"] --> s2["Script 2"] --> sn["Script n"]
    sn --> mesher["Mesher<br/>surface nets"] --> out["OBJ / STL file"]
    sn --> slicer["Slicer<br/>printer's layer height and pixel pitch<br/>in millimetres"] --> slices["PNG layer stack<br/>for a resin printer"]
    ron["pipeline.ron<br/>steps and parameters"] -.-> s1 & s2 & sn
    s1 & s2 & sn -.->|"any step"| preview["Raymarch preview"]
```

- Each script is a WESL function (plain WGSL also compiles as WESL) the host wraps in a compute pass. It reads one grid and
  writes the next (ping-pong textures). Step outputs are cached, so editing step k reruns
  only steps k to n.
- Grids stay on the GPU. The only readback is the mesher's input (or a snapshot).
- Scripts work in model units, so the same chain runs at preview and export resolution.
- A built-in re-distance step can be inserted where a script needs true distances.
- Saving a script reruns the pipeline from that step (Bevy asset hot reload).
- The slicer samples the result at the printer's layers and pixels, not at the grid's
  voxels, so model units need a scale in millimetres.

### Control

```mermaid
flowchart LR
    ui["Editor<br/>panel and keys<br/>file dialogs, unsaved-changes question"] --> run
    server["Control server<br/>distill/ methods on localhost"] --> run
    headless["Headless run<br/>distill export file dir"] --> run
    mcp["distill_mcp<br/>MCP over stdio<br/>a tool per command"] -->|"HTTP"| server
    protocol["distill_protocol<br/>methods, commands, answers<br/>JSON schemas"] -.->|"types and schemas"| server
    protocol -.->|"types and schemas"| mcp
    skill["modelling guides<br/>technique and judgement"] -.->|"built in, served as resources"| mcp
    run["command::run<br/>Command in, Outcome or CommandError out<br/>undo history and command log"] --> object["Open object<br/>mesh, pipeline, exports"]
    server -->|"library"| mcp
```

- Everything done to the object is a `Command` carried out by `command::run`. A new
  capability is a new command, so the editor, the control server and the headless run all
  get it; recording commands there gives undo and a log of who did what.
- Clients hold no logic: the editor only asks for paths and about unsaved changes before
  sending a command, and the MCP server only translates tools into control-server calls.
- Facts a model needs are never copied by hand into the MCP server or its guides. What the
  app can be asked and what it answers are `distill_protocol`'s types, which the app and
  the MCP server both compile, so the tool schemas come from them. What changes as the app
  runs, or lives in files (the script library's signatures and docs, the object's sizes
  and steps), is served by the app from its source.
- A model reuses rather than copies: what scripts share is a library function, documented
  with how to call it, and a script imports it. A change to a library function changes
  every object that uses it, so functions are added freely and changed with care.

### Crates

```mermaid
flowchart TD
    app["distill (app)<br/>viewer and editor shell"] --> plugin["distill_bevy<br/>pipeline components<br/>render-world step runner<br/>preview material"]
    plugin --> gpu["distill_gpu (wgpu only)<br/>voxelize kernel<br/>script runner, naga validation"]
    plugin --> core
    gpu --> core["distill_core (plain Rust)<br/>triangles, BVH, grid domain<br/>pipeline file, meshing, export"]
    app --> protocol["distill_protocol<br/>methods, commands, answers<br/>serde and schemars, no Bevy"]
    mcp["distill_mcp<br/>MCP server, no state"] --> protocol
    mcp -.->|"HTTP to the control server"| app
```

Only `distill` and `distill_bevy` should need changes on a Bevy upgrade; `distill_protocol`
and `distill_mcp` use no Bevy, and the MCP server reaches the app only over HTTP. `distill_core` is
tested on CPU in CI.

## Change log

| Date | Change |
| --- | --- |
| 2026-12-07 | Baseline recorded at `57c2a47`. Target set: mesh to SDF to script steps to mesh. |
| 2026-12-07 | Added `distill_core`. The BVH moved there and now splits spatially and rejects empty meshes. GPU triangles carry positions only. |
| 2026-12-07 | Added `SdfGrid` to `distill_core`: the voxelizer and the raymarcher now read the same grid uniform, so the SDF is drawn where it was sampled. Ray-triangle tolerances no longer depend on the mesh's scale. Added shader validation tests. |
| 2026-12-08 | Rewrote the raymarcher: it draws the cuboid's back faces so it works from inside, discards misses, writes the surface's depth and transforms normals correctly. It reads the camera from Bevy's view uniform, and its matrices update only when the entity moves. Fixed the fly camera's speed and multi-key movement. |
| 2026-12-08 | Closed the loop: `distill_core` meshes an SDF with naive surface nets and writes OBJ and binary STL. The E key exports every computed SDF to `temp/`. A round-trip test meshes an analytic sphere and checks distance, closure, orientation and volume. |
| 2026-12-08 | Added `distill_gpu`: a wgpu voxelizer that sizes buffers per mesh and writes a 3D storage texture, a blocking readback, and the shared WGSL modules, now imported as `distill::...`. GPU tests run it against the CPU reference, on lavapipe in CI. The app still voxelizes through `bevy_app_compute`. |
| 2026-12-08 | The app voxelizes with `distill_gpu` in Bevy's render world, into the texture the raymarcher samples, so the SDF no longer goes to the CPU and back. Buffers fit each mesh and every waiting mesh is voxelized in the same frame. Export and snapshots read the texture back on demand. Removed `bevy_app_compute`, the app's copy of the voxelizer and `strum`. |
| 2026-12-08 | Upgraded Bevy from 0.17 to 0.20 (wgpu 30, naga 30, glam 0.33). Bevy 0.20 composes shaders with WESL instead of naga_oil, so the shared modules, the voxelize kernel and the raymarcher are now `.wesl` modules; `distill_gpu` compiles with the `wesl` crate, with visibility off as Bevy does. |
| 2026-12-08 | The voxelizer takes the sign from generalized winding numbers instead of counting crossings along one ray. Each BVH node carries a dipole (summed area normal, centroid, radius) that stands in for its triangles when the voxel is more than two radii away. Signs are now right on meshes with holes, on self-overlapping regions, and where rays used to pass through shared edges. |
| 2026-12-08 | Added headless app tests that run the app's plugins on a GPU without a window. They check the render-world voxelization and readback against analytic spheres, several meshes voxelized in the same frame included. From outside, from inside its box and turned and stretched, they check the raymarcher's outline against the sphere, its depth with cubes just in front of and behind the surface, and its shading against the source mesh drawn by Bevy, so its shader is now compiled and exercised in CI. |
| 2026-12-08 | CI no longer runs the GPU tests: on Mesa's software Vulkan driver the headless app tests crashed intermittently, in a way that did not reproduce on the same driver locally. They skip in CI and run locally. |
| 2026-12-08 | Added `distill_bevy` and moved the BVH and voxelization plugins, the raymarch material and its shader into it; the shader is now embedded in the crate instead of loaded from the app's assets. The app keeps the window, camera and scene, and writes meshes and slices through its own `OutputPlugin`. The headless tests are now `distill_bevy` integration tests. |
| 2026-12-08 | Added a script runner to `distill_gpu`. A script is a WESL module defining `fn sdf(p: vec3<f32>, d: f32) -> f32`, run once per voxel to turn one SDF texture into another; it may import `distill::script` (grid, trilinear `sample_sdf`), `distill::sdf` (primitives and smooth combinators) and `distill::noise` (value noise, fbm). Its `override` declarations are its parameters (f32, i32, u32 or bool), listed with their types and defaults and set by name. Scripts are checked for the `sdf` signature, and values for unknown or missing parameters and for whether they suit the type, before reaching the GPU; anything wgpu still refuses comes back as an error rather than a broken pipeline. Example scripts are in `assets/scripts`, and GPU tests run each of them. The GPU tests are now split by subject under `tests/gpu`. |
| 2026-12-08 | The app runs a script on each mesh's SDF. `distill_bevy` now has a plugin and a component per stage: `VoxelizationPlugin` gives a `VoxelizedSdf`, the new `ScriptPlugin` the `SdfData` that is drawn and exported (the entity's `SdfScript`, or a copy) with a `ScriptStatus`, and the new `PreviewPlugin` takes the raymarcher; `DistillPlugins` adds them all. `VoxelizationData` is gone. Scripts are `.distill.wesl` assets, loaded as text and compiled on load and change, keeping the last version that compiled; steps rerun when the script compiles anew or its values change, without voxelizing again. Developer builds reload changed files. Grids now leave 10% of the mesh's size on each side for growth. The examples are renamed to `.distill.wesl`. |
| 2026-12-08 | Script compile errors carry their line and column in the script (`ShaderError::location`, `ScriptError::location`), with a one-line message beside the compiler's full report. `wesl` errors give the position directly; naga's positions are in the WGSL `wesl` prints, so they are mapped back by finding the enclosing declaration in the script and the same text within it. |
| 2026-12-08 | Added the script editor to the app: an egui side panel (`bevy_egui`, in the app crate only) to pick the model's script from `assets/scripts`, edit it, coloured by `wgsl-parse` (the lexer `wesl` compiles with) and with its error line marked, set its parameters, and save it. Edits go into the script's asset once the text rests for 0.2 s, so compiling and keeping the last good version stay in `distill_bevy`; the file changes on save, and files changed elsewhere are taken in unless there are unsaved edits. While the panel has the keyboard the app's keys are off, and with the cursor captured the panel is off. The panel docks on the left or right, with the 3D view beside it, or floats as a window over the scene; it draws through its own camera over the whole window, as the 3D camera's viewport shrinks for a docked panel. |
| 2026-12-08 | Pipelines: an entity's `SdfPipeline` names a `Pipeline` asset (`.pipeline.ron`, whose loader loads its scripts) of steps, each a script with its own values, run in order on the voxelized mesh. It replaces `SdfScript`; `ScriptStatus` becomes `PipelineStatus`, with errors per step. Each running step keeps its own texture, and a change reruns from the first step whose key differs. Steps switched off, or that cannot run, pass their input through, where a script with bad values used to keep its last result. Without steps the SDF is the voxelized texture itself, no longer a copy. `SdfData` gains `preview`, the image the raymarcher draws: the result or a chosen step's output. `PipelinePlugin` runs pipelines; `ScriptPlugin` only loads and compiles scripts. The editor lists the steps and edits the selected one's script and values. |
| 2026-12-08 | The app builds its pipeline from none: it starts with an empty `Pipeline` instead of the example file. The steps move to a pipeline window of their own, apart from the script panel: add a step (with a new blank script, held only as an asset in memory), remove, move up and down, rename, switch off, and preview any step through `SdfPipeline::preview`. `PipelineStep` gains an optional `name` (also in pipeline files), which no step key includes, so renaming reruns nothing. Step edits are plain functions over the list that keep the selected and previewed steps on the same steps. The panel no longer sets values, swaps a step's script or saves scripts to files: steps run their scripts' defaults, and saving the pipeline with its scripts waits for project files. |
| 2026-12-08 | The raymarcher finds the surface where the field crosses zero: it steps 0.9 of the field's value (between voxels the interpolated field can overstate the distance), then refines the step that went inside by regula falsi, where it used to stop half a voxel short. Normals come from central differences of a tricubic B-spline of the field, eight linear samples each, so shading has no facets at voxel boundaries. The headless raymarcher tests are tightened to match, and a new one draws a thin slab at a grazing angle. |
| 2026-12-09 | Grids are 256 voxels a side by default instead of 128, set by the new `VoxelResolution` resource; the headless tests keep 128. At 128 the example cow's ears are about a voxel thick, and a field sampled at voxel centres can stay above zero all the way through such a part, so a march that draws only zero crossings breaks them up. Drawing a ray's closest approach as a hit was tried and rejected: it hid the break-up at 128 but added a dark fringe at 256, as it thickens every silhouette, so it fixed the march for one resolution rather than the field. Thin parts are left to the field's resolution, a stopgap until it is chosen per mesh. A texture is now 64 MB, and every pipeline step keeps one. |
| 2026-12-09 | Objects are files. The app opens one object at a time from a `.distill.ron` file, or imports an OBJ mesh as a new object with an empty pipeline, and saves it through native file dialogs (`rfd`), from buttons atop the pipeline window or Ctrl+O, Ctrl+S and Ctrl+Shift+S. One RON text file holds the source mesh, the steps and each script's whole source, so an object opens anywhere with nothing else; strings are unescaped so it reads and diffs line by line, and a format version guards later changes. Scripts and pipelines are saved only inside objects: there are no script or pipeline files to save on their own, and `.pipeline.ron` files are read-only examples. The window title marks unsaved changes, and opening, importing or closing the window with unsaved changes asks first. The app starts with nothing open, or on the file named on the command line; the example meshes stay in `assets/models` to import. New steps are named after the ones already there, so names stay unique in an opened object. The raymarched preview becomes a child of its mesh, a grid's width beside it, instead of a separate entity at a fixed (0, 0, 6): replacing the model no longer leaves the old preview behind, and the preview follows the mesh's transform. Each model is scaled on screen to 2 units along its longest side, so a mesh 0.15 units across (the bunny) and one 1.7 across (the cow) both fill the view; only the transform changes. The preview's proxy box is moved onto its grid: Bevy's `Cuboid` is centred on the origin, so a mesh whose middle is away from its own origin (the bunny's is 0.11 units above it) had the top of its field cut off by the box. |
| 2026-12-09 | Voxelizing and pipeline runs share one way of doing work for entities in the render world, `render_jobs`, instead of each keeping its own channel, queues, extraction, recording and receiving. Each implements `RenderJob`: its request, a key telling a request from the one replacing it, the job copied into the render world, how it is recorded and what comes back. Behaviour is unchanged; a new kind of GPU work, such as a coarse distance grid for the raymarcher, needs only its own implementation. |
| 2026-12-09 | Snapshots and exports go to `temp/` in the folder the app runs from, not a path fixed when the app was compiled, and each press writes into a new numbered folder (`temp/snapshot-NNN`, `temp/export-NNN`), so a second snapshot or export no longer overwrites the first. The signed-distance snapshot's comments named negative values outside; negative is inside. Removed code nothing used: three spare camera markers (one misspelt), a camera spawner, the camera configuration's setters, two cursor helpers, and the allowances that hid them. |
| 2026-12-09 | The raymarcher counts each ray's samples of the field (its march steps and the eight steps refining a hit), and a step-count view draws every ray through the grid, hit or not, unlit, on a fixed ramp from blue (none) through green to red (128 or more). The `PreviewView` resource picks the view for every preview, as a uniform, so switching rebuilds no pipeline; it is picked from a dropdown of icons, named in tooltips, in a toolbar centred at the top of the 3D view. It measures where the raymarcher spends its time before speeding it up. A headless test draws the sphere in the view: misses are drawn, a ray meeting it head on takes about 12 samples and rays grazing it about 23. |
| 2026-12-09 | wgpu is built with its `std` feature, which keeps error scopes per thread. Without it there was one stack of scopes for every thread: Bevy compiling pipelines on its task threads and a script being built in the render world pushed and popped on it at once, out of order, and wgpu panicked, in about half the runs that opened an object with steps. A GPU test pops a scope while another thread has pushed one since. |
| 2026-12-09 | The raymarcher's shader is split into WESL modules registered as `distill_bevy::raymarch::...`: `field` holds the field's bindings, sampling and normals, `march` the sphere trace and the zero crossing, and `views` the step-count colour. `raymarcher.frag.wesl` only puts them together, so new ways of looking at the field go in modules of their own or in materials of their own rather than in the fragment shader. Nothing it draws changed. |
| 2026-12-09 | Added a section view. The `SectionView` resource (on, axis, which side is cut away, position across the grid) cuts every preview: the raymarcher marches only the part of each ray the half-space keeps, from a uniform and the new `raymarch::section` module, and draws nothing else of it. The plane is an entity of its own, a `SectionPlane` child of each preview's cuboid whose transform follows `SectionView`, so a gizmo can move it later. Its alpha-blended material samples the same texture through `raymarch::field`: blue inside the solid and opaque, orange outside and half see-through, darker away from the surface, with a line every 8 voxels of distance and a white line on the surface. The toolbar switches it on and picks the axis, the side and the position. The toolbar is now one row of controls, and the step-count ramp moved out of it to a key centred at the bottom of the 3D view, which also shows the section's colours, so the toolbar keeps its width as views change. Headless tests look at a section through a sphere from both sides of the cut. |
| 2026-12-09 | The camera orbits the model with the mouse instead of flying with a captured cursor. `OrbitCamera` (target, distance, yaw, pitch) sets the camera's transform: left-drag orbits, right-, middle- or Shift + left-drag pans so the grabbed point follows the cursor, and the wheel zooms about the point under the cursor on the plane through the target. The cursor is always free: no capture, Shift + L or W A S D. A drag or zoom starts only over the camera's viewport and where `EguiWantsInput` says egui does not want the pointer, and a drag goes on over a window until its button is let go. `bevy_egui` no longer absorbs Bevy's input, which would have ended such drags; the export and snapshot keys run only while egui does not want the keyboard instead. |
| 2026-12-09 | One keymap, `keymap::KEYMAP`, lists every action with its name and keys, and keys and buttons both send an `Action` message, which the object, output and camera read. App actions hold Ctrl and go through egui's shortcuts: open, save and save as as before, export mesh on Ctrl+E and export slices on Ctrl+Shift+E instead of E and C. View keys are single keys read from Bevy, as egui does not tell the numpad from the number row, and act only over the 3D view while no text field has the keyboard: F frames everything shown and Numpad 1, 3 and 7 turn the camera to the front (from -X), side (from +Z) and top. ? shows a list of the controls, built from the table, with the mouse's. The pipeline window gains Export mesh and Export slices buttons and a picker for what the slices show, which replaces Shift+C; the toolbar gains a camera menu and a ? button; tooltips name each action's keys. |
| 2026-12-09 | Added a control server, behind the `remote` feature (off by default, `mise run run-remote`): Bevy's remote protocol on localhost:15702, with distill's own methods beside Bevy's. `distill/screenshot` writes the window to a PNG, through a file renamed into place so a reader never sees half of it; `distill/action` sends any keymap `Action` by name; `distill/camera` moves the orbit camera and returns where it is; `distill/status` returns the open object, whether it is unsaved, its steps with their compile and step errors, and the frame time. `scripts/brp` calls a method from the shell and waits for a screenshot's file. |
| 2026-12-09 | Added `Command`: everything done to the object as data, carried out in one place, `command::run`, which answers with an `Outcome` or a `CommandError`. Each kind is a system run with its fields as input: open, import and save in the object module, the step edits (add, remove, move, switch, rename, set script, set value, preview) in its new `steps` module, mesh and slice export in the output module, which now return the files they wrote. The pipeline window sends step edits as command messages instead of editing the pipeline itself; export keys and buttons send export commands; a failure is shown as an error. File dialogs and the unsaved-changes question stay with the editor and the object, before a command, and save through the same function as the save command. Moving a step now takes it to any place, the steps between shifting along, and a blank name clears a step's name. The control server's `distill/command` runs any command and answers with its outcome; opening over unsaved changes is refused unless asked to discard them. |
| 2026-12-09 | Added `crates/distill_mcp`, an MCP server over stdio registered in `.mcp.json`. Its tools are `status`, `screenshot` (an image), `command` and `camera` (with front, side, top and frame-all views); each calls the running app's control server and does nothing itself, so a gap it shows is filled in the app. It depends only on `serde_json` and `thiserror`: HTTP to localhost and base64 are written out. |
| 2026-12-10 | Target: the data flow gains the slicer, which samples the result at a resin printer's layers and pixels in millimetres, as slices are an output for printing rather than a debug view. A new Control view puts `command::run` at the centre, with the editor, the control server and a headless run as its clients, the MCP server and a skill on top, and undo and a command log recorded there; facts a model needs are served by the app rather than copied. The crates gain `distill_mcp`, which reaches the app over HTTP only. |
| 2026-12-10 | Added `crates/distill_protocol`: the control server's method names, parameters and results, and `Command`, `Outcome` and `SliceKind` (which replaces the app's `SnapshotType`), as plain types with `serde` and `schemars`, shared by the app and the MCP server so the MCP server's schemas are generated rather than restated by hand. The app's `Command` messages are now `RunCommand`, as the protocol's types cannot carry Bevy derives; the picked slice kind is the `PickedSliceKind` resource. The status, camera and screenshot answers are typed, with the same JSON as before. The MCP server offers one tool per command in place of its one `command` tool, each described from the command's doc comments, and `status` declares its output schema. Target: the protocol crate joins the crates and the Control view. |
| 2026-12-10 | `PipelineStatus::is_settled` says whether the SDF is what the pipeline now asks for: the mesh voxelized, every enabled step's script compiled as it stands (or failed to), and the last run asked for done. The control server's status gains the model's bounds and the grid (min, max, resolution, voxel size) in model units, the pipeline's `settled`, each step's parameters with type, default, whether required and the value given, values that name no parameter, and each step's script when asked. Slice exports answer with their folder and count instead of every path. The MCP server answers a command that changes the object once the pipeline has settled, with the status beside its outcome, waits before exports, lets the status wait, and writes answers as compact JSON. |
| 2026-12-10 | The control server renders without the editor: `distill/render` draws the result, the source mesh or both from a camera of its own into an image, framed on its subject (the result on the source's bounds where the preview draws them, not the padded grid), turned as the app's camera is unless told otherwise, and captured a few frames later, once the camera has drawn. The source and the result each also draw on a render layer of their own, and the lights light every layer, so a render sees only its subject, without gizmos. `distill/view` sets the preview's mode and its section. Frame-all and renders share their fitting. The MCP server gains `render`, which waits for the pipeline to settle and answers with the image, and `view`. |
| 2026-12-10 | The MCP server runs on `rmcp` and tokio in place of its own JSON-RPC loop: `rmcp` negotiates the protocol version (2024-11-05 to 2026-07-28, where it answered with whatever the client asked for) and handles the handshake, and the tools are built as its `Tool`s and answer as its `CallToolResult`s. The tools and what they do are unchanged. Each call to the app still blocks, run on tokio's blocking threads, so a slow tool no longer holds up the others. Resources, prompts, progress and cancellation can now be added on `rmcp`. |
| 2026-12-10 | The script library grows for reuse: `distill::sdf` gains `plane` (a half-space, for cutting flat) and `shell` (hollowing inward, keeping the outside), `distill::script` gains `blur` (the field averaged around a point), and each documents how to call it. The `script` module's opening comment shows a whole script and the rules a field follows. `distill_gpu`'s `reference` makes what a script author reads of a module from its source: its opening comment and its `///`-documented items without bodies, so `///` marks what scripts may use. The control server's `distill/library` serves the references of `SCRIPT_MODULES` (`sdf`, `noise`, `script`), and the MCP server offers them as resources at `distill://library/<module>`; its instructions say to read and reuse them. The ripple example says how it makes the field steeper. |
| 2026-12-10 | The script library grows. `distill::sdf` gains `round_box`, `cylinder`, `capsule`, `cone` (capped, with two radii) and `ellipsoid` (not exact, said so; its centre, where the formula is 0 / 0, answers the smallest radius). The new `distill::space` moves space: `rotate`, `mirror`, `repeat` (a limited number of copies), `twist` and `bend` each give the point to evaluate a field at, so they apply to a shape or, through `sample_sdf`, to the model itself. GPU tests check each against a formula on the CPU, and which way rotations and bends turn. |
| 2026-12-10 | The script guide and the MCP server's instructions teach a pipeline of small steps, one job each and named for it, in place of one script doing everything: the guide's whole script is a single cut, and it works a piggy bank as three steps in order (flat base, hollow, coin slot). `shell`'s docs say to put the step that cuts before the step that hollows. |
| 2026-12-10 | The MCP server serves modelling guides as resources, `distill://skill/modelling` and `distill://skill/recipes`: the working loop, planning a pipeline of small steps, the two ways to change a model, which steps keep true distances and where a cut goes around hollowing, choosing sizes, diagnosing results, and common objects as pipelines. They are written in `crates/distill_mcp/skill/` and built into the server, so every MCP client gets them, with or without the app running; the instructions say to read them before modelling. Three modelling tasks to test them with are in `skill/evals/`. |
| 2026-12-10 | The model can be measured. `distill_core`'s `Field` answers questions about a field on its grid on the CPU: its value at any point (interpolated as the scripts' `sample_sdf` reads it), the box around the solid within a region (voxels inside, out to where the surface crosses towards a neighbour), and every place a ray crosses the surface, nearest first, so the thickness of each wall it passes (stepped half a voxel at a time, each crossing then halved down). A pipeline run sends back the texture of every step's result and of the voxelized mesh, so `SdfData` reads back any of them, not only the result. The control server's `distill/measure` reads the result's field, or a chosen step's, and answers a batch of extents, rays and points; the MCP server's `measure` tool waits for the pipeline to settle first. The modelling guide measures to place parts, rather than reading positions off renders or parsing the mesh file, which holds only the source. |
| 2026-12-10 | The Current architecture is split by part under a diagram of the whole system (who drives it, the app, the GPU, files in and out) and one of the crates: from mesh to model, pipelines and scripts, the preview, the open object and commands, the control server and MCP, and tests. A part gets a diagram only where it shows how pieces connect, with boxes that only name a thing and its job; features (the section, view modes) and which function does what are in the text, in place of one diagram of every plugin with implementation details in its boxes. The details are in the text under each diagram. |
| 2026-12-10 | The rules the code keeps are written out in one place. Beside this file: `EXTENDING.md`, how to add a command, a control-server method, a library function, a guide or an eval; `GLOSSARY.md`, the terms. Each part of the Current architecture ends with where its code is, and every top-level module says what it holds in its `//!` comment. A test fails when a path the docs name no longer exists, and the MCP server's tests fail when an eval does not allow one of its tools or its case and grader differ. |
| 2026-12-10 | The section plane can face any direction, not only square to an axis: `SectionView` holds a direction, the raymarcher and the plane's shader find the plane in each grid from it, and the plane's square covers the grid however it is tilted, drawn only inside it. The editor draws handles on the plane over the model: an arrow that a drag slides along the way the plane faces, and two rings that a drag turns to tilt it about its centre. The camera starts no drag while something in the view has the pointer, so grabbing a handle does not orbit. `distill/view` and the MCP server's `view` take a direction beside an axis, and answer with the direction, and the axis only when the plane is square to one. |
| 2026-12-10 | The editor has a ruler. While it is on, the point on the surface under the cursor is marked with its coordinates, a click places a point, and two points are joined by a line labelled with how far apart they are, in model units; an end can be dragged. Points are found on the CPU by `Field`'s rays, past the part the section cuts away, through a copy of the field the preview draws, read back when the ruler first needs it after the pipeline has run and settled. The camera menu's icon is a movie camera, from egui's emoji-icon-font. |
| 2026-12-10 | The editor has a thickness gauge beside the ruler, one measuring tool on at a time. At the surface under the cursor it reads the wall's thickness along the surface's normal, and the gaps out to the next solid and beyond the wall; on a cut face, across the wall in the plane. `Field` gives the field's normal. The tools share one copy of the field and one way of finding the surface under the cursor. |
| 2026-12-10 | The key shows the size and volume of the model as the preview draws it, in model units. Each time the field changes and the pipeline settles it is read back without waiting for the GPU (`distill_gpu::start_read_sdf`), and `Field` works out the box around the solid and its volume on another thread; the measuring tools share the copy, kept only while one is on. A voxel counts towards the volume in part where the surface crosses it. |
| 2026-12-10 | `distill/measure`, and so the MCP `measure` tool, gives the solid's volume when asked, with the same `Field::volume` as the key. |
| 2026-12-10 | Measuring is finished for now. Holding Shift keeps the ruler's line along an axis. While the section is on, the rectangle around the solid it cuts is drawn on the plane and sized in the key, found by `Field::extent_in_plane`. A thin-wall view colours the surface where the wall behind it is thinner than a threshold (`ThinWalls`), measured in the raymarcher by walking in along the normal; `distill/view` sets both. |
| 2026-12-10 | Added undo, redo and a history of changes to the steps. Each command's change is noted with who sent it, the user or an agent through the control server, and other changes, such as typing in the script editor, as the user's. `Undo` and `Redo` are commands, so the keys (Ctrl+Z, Ctrl+Shift+Z, left to a text field while it has the keyboard), the pipeline window and the MCP tools share them; the status names the next change each would make. |
| 2026-12-10 | Added the headless run, `distill run FILE --export DIR`: it runs an object's pipeline without a window, writes the result and exits with a code that says whether every step ran. The window's parts of the object plugin moved into `ObjectWindowPlugin`. |
| 2026-12-10 | Exports are named after the object (`cow.obj`, `cow_occ_000.png`), rather than after its entity, which changed from run to run, or after the `name` the export commands take. |
| 2026-12-11 | The headless run became a subcommand per job: `distill run FILE --export DIR` is now `distill export FILE DIR`, and every subcommand shares the file and `--timeout`. The `mise run headless` task is gone. |
| 2026-12-11 | Added `distill measure`, which asks with flags what `distill/measure` answers, and a benchmark of modelling tasks in `assets/benchmark/` checked with it. Measuring moved into `src/measure.rs`, so it is built without the `remote` feature, and each ray crossing gives the surface's normal. |
| 2026-12-11 | Added the sign view, an x-ray of the inside: each ray through the grid shaded by how much of it is inside the solid, red where the grid's edge is inside. |
| 2026-12-11 | Each view of the raymarcher is a function in `raymarch::views`, given the fragment's ray from a new `raymarch::ray` module; the fragment shader only finds the ray and calls the view. |
| 2026-12-11 | The grid is a box fitted to the mesh rather than a cube around its longest side, with as many voxels as before, so long and flat models get smaller voxels: 1.5 times smaller on the cow. |
| 2026-12-11 | The grid leaves the room the steps say they need, from `override reach` in their scripts, in place of a fixed 10% of the mesh; a check of each result's faces gives more room to sides it comes close to, voxelizing again, so a step that turns the model no longer cuts it off. The status reports the room and any face the result is still cut off at. |
| 2026-12-11 | The result is drawn at the centre of the world, where the model's entity is, and no longer moves when the grid grows. The model's entity is hidden; the source mesh is drawn as a child of it to the left, only with the `distill-dev` feature, so `render` frames it only there. |
| 2026-12-12 | A result that runs on past a side of the grid, such as a ground plane, no longer grows it: the side is reported as cut and the grid keeps its voxels. Room grown for a moved model doubles until it fits, then shrinks to the solid's box, and reach the grid's margin holds takes no room. |
| 2026-12-12 | Each run measures how steep every field it wrote is, in `distill_gpu`'s new `SteepnessCheck`; the preview's marches step that much shorter, so a script that scales the field no longer leaves holes, and the status reports the result's steepness. |
| 2026-12-12 | A script's NaN is replaced by its input and infinity by the grid's diagonal, so a script that divides by zero no longer breaks the preview, the mesher or the face check. |
| 2026-12-12 | The preview's marches are safe on steep fields: their step limit is sized from the grid's diagonal rather than fixed at 2048, which a long grid through a steep field outran, leaving holes; steepness also takes the length of the field's gradient, which a field sloping across the axes changes by up to √3 times more than along any one; and a field a run is asked to rewrite is marched as the steepest from that moment until a measure of what it now holds is back, rather than by its old measure, while the status keeps reporting the last measure. |
| 2026-12-12 | Grown room is cut back to the box of the result's voxels within two voxels of its surface, the face check's own measure of near, rather than to the solid's box. A step that thinned a part to nothing, such as a shrink after a turn, left values just over zero past the solid; room cut to the solid put them at a face, which grew it back, and the grid resized for ever. |
