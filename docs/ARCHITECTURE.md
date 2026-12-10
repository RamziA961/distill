# Architecture

distill turns a mesh into a signed distance field (SDF), runs user shader scripts over it in
sequence, and turns the result back into a mesh.

This file holds two views:

- **Current:** what the code does today. Update it in the same change that alters the
  architecture, and add a row to the [change log](#change-log).
- **Target:** what we are aiming for. It is a working hypothesis: change it when observation
  or progress shows a better design, and record why in the change log.

## Current

Bevy 0.20. A Cargo workspace of six crates:

- `distill`: the Bevy app. Window, orbit camera, the scene, writing SDFs out as meshes
  and PNG slices, the open object (a mesh and its pipeline, opened from and saved to one
  `.distill.ron` file, or imported from an OBJ mesh, through native file dialogs), and the
  editor (`bevy_egui`, used by the app only): a pipeline window
  that builds the model's pipeline from none, adding steps with new blank scripts that
  live in memory, removing, moving, renaming, switching off and previewing them; and a
  script panel that edits the selected step's script asset live. The keymap is one table of
  the app's actions and their keys; keys and buttons both send an `Action` message.
  Everything done to the object (open, import, save, export, and each edit to its
  pipeline) is a `Command` (from `distill_protocol`), data that says all it needs, and
  `command::run` is the one
  place each is carried out, answering with an `Outcome` or a `CommandError`. Each kind is
  a system of its own, run with its fields as input: the file commands and the step
  commands in the object module, the exports in the output module. The pipeline window
  and the keys send commands as messages, run once a frame, with failures shown as an
  error; dialogs and asking about unsaved changes happen before a command is sent, and the
  file dialogs save through the same function. With the `remote` feature, a control server
  (Bevy's remote protocol) takes `distill/` methods for commands, screenshots, renders,
  the preview's view, measuring, actions, the camera and status, reading and answering with
  `distill_protocol`'s types. `distill/library` serves the script modules' references,
  made from `distill_gpu`'s own sources. A render draws the result, the source or both from a camera
  of its own into an image, framed on them; the source and the result are each drawn on a
  render layer of their own as well as the default one, so it sees only its subject. The status
  holds the model's bounds and the grid in model units, each step's parameters with their
  defaults and values (and its script when asked), its errors, and whether the pipeline
  has settled. `distill/measure` reads the field of the result, or of a chosen step, back
  from the GPU and answers with `distill_core`'s `Field`: the solid's box within regions,
  every place rays cross the surface, and the distance at points.
- `crates/distill_bevy`: the Bevy plugins, one per stage, each giving the entity a
  component: `BvhPlugin` a `BvhData`, `VoxelizationPlugin` a `VoxelizedSdf` (voxelized in
  the render world, at the `VoxelResolution` resource's resolution, 256 by default), `PipelinePlugin` the `SdfData` everything downstream reads (with a
  `PipelineStatus`, which also says whether the pipeline has settled: every enabled
  step's script compiled as it stands and the last run asked for done; it reads back the
  result, the voxelized mesh or any step's result, as the last run left them), and `PreviewPlugin` the raymarched preview, whose shader is embedded in
  the crate. `ScriptPlugin` loads and compiles the scripts pipelines run. `DistillPlugins`
  adds them all.
- `crates/distill_protocol`: what can be asked of the running app and what it answers,
  shared by the app and its clients: the control server's method names, their parameters
  and results (`Status`, `CameraParams`, `Screenshot`...), and `Command`, `Outcome` and
  `SliceKind`. Every type derives a JSON schema (`schemars`) whose descriptions are its doc
  comments; `command_schemas` splits `Command`'s into one schema per command. No Bevy.
- `crates/distill_mcp`: an MCP server over stdio for driving the running app from an MCP
  client, on `rmcp` (the protocol, its versions and its handshake) and tokio. It holds no
  state: each tool (`status`, `render`, `screenshot`, `view`, `measure`, `camera`, and
  one per command) is a call to the control server, over a few lines of blocking HTTP client run
  on tokio's blocking threads, so tools run side by side; renders and screenshots come
  back as images. Its tool schemas are `distill_protocol`'s, so they cannot drift from
  what the app reads. A command that changes the object answers once the pipeline has
  settled, with the status beside its outcome; exports, renders and measuring wait for it
  first. It
  polls the status for that, as the control server answers each call at once. The
  library's modules are its resources, at `distill://library/<module>`, read from the app,
  beside its modelling guides at `distill://skill/<name>`: the judgement no tool or
  reference gives (planning a pipeline, which steps to run in which order, choosing sizes,
  recipes), written in `crates/distill_mcp/skill/` and built into the server, so any MCP
  client gets them, with the app running or not. `skill/evals/` holds modelling tasks to
  test them with. `.mcp.json` registers it.
- `crates/distill_core`: engine-independent geometry, BVH, grid, mesher and mesh writers,
  and `Field`, questions about a field on its grid (its value anywhere, the solid's box
  within a region, where a ray crosses the surface) answered on the CPU.
- `crates/distill_gpu`: GPU passes written against wgpu, and the shared WESL modules
  (`distill::common_types`, `distance_fns`, `util_fns`, and for scripts `script`, `sdf`,
  `space` and `noise`). Its voxelizer writes into a 3D texture and is tested on a GPU against
  `distill_core`. Its script runner compiles a user script, a WESL `fn sdf(p, d) -> f32`,
  and runs it once per voxel from one SDF texture into another; the script's `override`
  declarations are its parameters, set by name. Example scripts are in `assets/scripts`.
  `SCRIPT_MODULES` names the modules meant for scripts, and `reference` makes what a
  script author reads of one: its opening comment and each item documented with `///`,
  docs and signature, without bodies. `///` marks what a script may use; the host's
  bindings and helpers carry plain comments.

`distill_bevy` runs `distill_gpu`'s voxelizer in Bevy's render world, into the
`VoxelizedSdf`'s texture. Work done for entities in the render world goes through one
mechanism, `render_jobs`: a kind of work implements `RenderJob`, saying which component
asks for it, what key tells a request from the one replacing it, how to copy it into the
render world and how to record it. Shared systems extract each request once, record every
job whose inputs are on the GPU into one command encoder before the frame draws, and send
what was submitted back to the main world, which takes it from `JobsDone`. Voxelizing and
pipeline runs are its two kinds. The mesh's `SdfPipeline` then runs on it to give the `SdfData`
export and snapshots read: its steps in order, each a script with its own values, reading
what the step before wrote. Without a pipeline, or without steps, the SDF is the voxelized
texture itself. Pipelines are `.pipeline.ron` assets whose loader loads their scripts.
Every step that runs writes its own texture and keeps it; each step has a key (script,
compiled revision, values), and a change reruns from the first step whose key differs, in
one command encoder, never voxelizing again. A step switched off, or one that cannot run
(values its script refuses, a script that never compiled, failed to load or was removed),
passes its input through and its error is on the entity's `PipelineStatus`. The preview
draws `SdfData::preview`, the result or any chosen step's output, shaded or, as the
`PreviewView` resource says, as a step-count view that colours every ray through the grid
by its samples of the field, misses included, on a proxy cuboid that is
a child of the mesh's entity, a grid's width beside it along +Z: it moves, turns and scales
with the mesh and is despawned with it. The `SectionView` resource puts a section through
every preview: a plane square to an axis of the model's space, at a position across the
grid, cutting away one side. The raymarcher learns only the half-space, as a uniform, and
marches the part of each ray it keeps. The plane is a `SectionPlane`, a child of the
preview's cuboid whose transform follows `SectionView`, with its own alpha-blended
material and shader: it samples the same texture through `raymarch::field` and draws the
field where it crosses the grid, opaque inside the solid and partly see-through outside,
with contour lines and a white line on the surface. Scripts are Bevy assets,
`.distill.wesl` files loaded as text (Bevy's shader loader claims plain `.wesl`) and
compiled whenever they load or change; the last version that compiled keeps running past a
broken edit, and its error is kept in the `Scripts` resource. The app reloads changed files
in developer builds.

The app works on one object at a time, held in its `OpenObject` resource: the model entity,
its pipeline and the source mesh. An object file is RON text holding a format version, the
pipeline's steps (name, switch, values and the script's whole source) and the source OBJ,
with strings written unescaped so scripts and the mesh read line by line. Opening one, or
importing a mesh, spawns a new model in place of the old, its mesh parsed by `bevy_obj`, its
transform scaled so its longest side is 2 units on screen whatever the mesh's units (the
grid, scripts and exports keep the mesh's units), and
each step given a `ScriptSource` asset of its own that lives only in memory; saving writes
the steps back from those assets, after putting in edits still settling in the editor.
Changes are unsaved while the steps differ from those last opened or saved; then opening,
importing and closing the window ask first. File dialogs run on the IO task pool and are
polled each frame. Grids leave 10% of the mesh's size on each side
for scripts that grow it. The SDF reaches the CPU only when export or snapshots read it
back. Shaders are WESL, as Bevy's are: `distill_gpu` compiles its kernel with the `wesl`
crate and validates it with naga, and `distill_bevy` registers the shared modules with Bevy
as embedded `distill::...` modules, so the raymarcher imports them. The raymarcher's own
modules are registered the same way, as `distill_bevy::raymarch::...`: `field` (the field's
texture and grid, sampling and normals), `march` (sphere tracing to the surface, counting
samples), `section` (the half-space the section keeps) and `views` (colours for views that
show what the march did), so `raymarcher.frag.wesl` only puts them together. Tests compile the library
and the kernel and check the raymarcher's grid uniform against the shared struct. Headless
tests in `distill_bevy` run its plugins on a GPU without a window: spheres go through the BVH, the
render-world voxelizer and the readback, scripts run on them as one-step pipelines (from
memory and from an example file; edited, broken, with bad values and removed), pipelines
chain steps (rerunning from the changed step, skipping, passing through, adding and
removing steps, choosing the preview, loading from a file), and the raymarcher draws one
into an image from outside, from inside its box, and turned and stretched. Each image is
checked for its outline (to half a voxel), its depth (probes half a voxel from the surface)
and its shading against the mesh drawn by Bevy. A section through the sphere's middle,
seen from the side cut away, shows the plane opaque inside the solid; seen from the side
kept, the near half hides it; around the sphere it is see-through on both. A slab two voxels thick, seen about 1°
from edge-on, must show no holes and not reach a quarter of a voxel past its faces. The
tests voxelize at 128, the resolution their limits were measured at.

```mermaid
flowchart TD
    object_file["*.distill.ron object file<br/>or an OBJ mesh to import"] -->|"file buttons, file dialogs"| object["ObjectPlugin (app)<br/>OpenObject: model, pipeline, source mesh<br/>model scaled to 2 units, mesh units kept<br/>unsaved mark, asks before discarding"]
    object -->|"bevy_obj parses the mesh"| mesh["Mesh asset"]
    object -->|"a ScriptSource per step<br/>a Pipeline asset"| steps
    steps -.->|"saved: steps with their scripts' source"| object_file

    subgraph core_crate["distill_core (plain Rust)"]
        bvh_build["Bvh::build<br/>median split on the longest centroid axis<br/>leaf size 4, triangles reordered per leaf<br/>a dipole per node for winding numbers"]
        grid["SdfGrid::fit<br/>cube of cubic voxels around the mesh<br/>margin: 10% of the mesh for growth, plus 4 voxels"]
        nets["surface_nets<br/>one vertex per crossed cell<br/>not manifold where a cell holds two sheets"]
        writers["TriangleMesh::write_obj / write_stl"]
    end

    subgraph gpu_crate["distill_gpu (wgpu)"]
        library["shared WESL modules (package distill)<br/>distill::common_types, distance_fns, util_fns"]
        gpu_vox["Voxelizer<br/>per-mesh buffers, 3D storage texture<br/>BVH closest point for the distance<br/>generalized winding number for the sign:<br/>right on open and self-overlapping meshes"]
        readback["read_sdf<br/>blocking texture to CPU copy"]
        script["Script + ScriptStep<br/>user fn sdf(p, d), overrides as parameters<br/>one texture in, one out, chained by ping-pong"]
    end

    subgraph bevy_crate["distill_bevy (Bevy plugins)"]
        subgraph bvh_plugin["BvhPlugin"]
            build["bvh_system<br/>reads mesh triangles<br/>logs and skips unusable meshes"]
        end

        subgraph vox_plugin["VoxelizationPlugin"]
            queue["queue_voxelization<br/>VoxelResolution³ grid, 256 by default, empty R32Float 3D Image<br/>GPU-only, no CPU copy"]
            jobs["Voxelize render job (render world)<br/>after the Image reaches the GPU<br/>all pending meshes in one submit"]
            receive["receive_voxelized<br/>channel back to the main world"]
        end

        subgraph script_plugin["ScriptPlugin"]
            compile["compile_scripts<br/>.distill.wesl assets, when their text changes<br/>keeps the last version that compiled"]
        end

        subgraph pipeline_plugin["PipelinePlugin"]
            steps["add_sdf + queue_runs, then the Run render job<br/>SdfPipeline steps in order, each kept<br/>reruns from the first changed step"]
        end

        subgraph preview_plugin["PreviewPlugin"]
            spawn["spawn_raymarch_render_targets<br/>proxy cuboid over the grid bounds<br/>shaded or step-count view (PreviewView)<br/>a child of its mesh, a grid's width beside it<br/>no shadow"]
            sync["update_raymarch_transforms<br/>PostUpdate, only when GlobalTransform changes"]
            plane["spawn_section_planes + update_section_planes<br/>SectionPlane, a child of each cuboid<br/>transform and visibility from SectionView<br/>alpha blended, no shadow"]
        end
    end

    subgraph editor_plugin["EditorPlugin (app)"]
        window["pipeline window<br/>open, import mesh, save, export mesh, export slices<br/>add, remove, move, switch off, preview"]
        toolbar["toolbar, top of the 3D view<br/>view dropdown: shaded, step count<br/>section: on, axis, flip, position<br/>camera views, list of controls<br/>one row; legends in a key at the bottom of the 3D view"]
        panel["script panel<br/>step name, edit, errors"]
    end

    subgraph output_plugin["OutputPlugin (app)"]
        snap["export_slices<br/>PNG slices to a folder or a new temp/snapshot-NNN<br/>answers with the files written"]
        export["export_mesh<br/>answers with the files written"]
    end

    mesh --> build
    build --> bvh_build
    bvh_build -->|"BvhData component<br/>48-byte nodes and triangles"| queue
    queue <-->|"fit to the BVH bounds"| grid
    queue -->|"VoxelizedSdf + AwaitingSdf"| jobs
    jobs --> gpu_vox
    gpu_vox -->|"writes the voxelized texture"| receive
    receive --> steps
    scripts_dir["assets/scripts/*.distill.wesl"] -->|"ScriptSource asset"| compile
    pipelines_dir["assets/pipelines/*.pipeline.ron<br/>examples, read only"] -->|"Pipeline asset, loads its scripts"| steps
    compile -->|"Scripts resource"| steps
    compile -->|"errors, parameters"| panel
    panel -->|"settled edits into the ScriptSource asset"| compile
    window -->|"Command messages: step edits, exports"| command["command::run<br/>Command: open, import, save, export, step edits<br/>answers with an Outcome or a CommandError"]
    remote["control server, remote feature<br/>distill/command"] --> command
    command -->|"steps, in the Pipeline asset<br/>new scripts as ScriptSource assets"| steps
    command -->|"SdfPipeline::preview"| steps
    command -->|"open, import, save"| object
    command --> snap
    command --> export
    toolbar -->|"PreviewView resource"| spawn
    toolbar -->|"SectionView resource"| spawn
    toolbar -->|"SectionView resource"| plane
    spawn --> plane
    steps --> script
    script -->|"each step writes its own texture<br/>SdfData: result and preview"| spawn
    steps -->|"SdfData computed"| snap
    steps --> export
    snap --> readback
    export --> readback
    export --> nets
    nets --> writers
    writers -->|"one OBJ and one STL per entity in a new temp/export-NNN"| out["mesh files"]
    library -.->|"registered as Bevy shaders"| frag
    library -.-> gpu_vox
    spawn -->|"same Image, same SdfGrid uniform"| frag["raymarcher.frag.wesl, embedded in distill_bevy<br/>imports raymarch::field, march, section, views<br/>marches only the part of each ray the section keeps<br/>sphere trace on the cuboid's back faces, 0.9 of each value<br/>hit refined to the field's zero crossing<br/>normals from a tricubic B-spline of the field<br/>discard on miss, writes surface depth<br/>StandardMaterial extension, PBR lighting"]
    sync -.->|"local/world matrices"| frag
    plane -->|"same Image, SdfGrid, local_from_world"| plane_frag["section_plane.frag.wesl<br/>imports raymarch::field<br/>blue inside, orange outside, contours every 8 voxels<br/>white surface line"]
    cam["CameraPlugin<br/>orbit camera: left-drag orbits, right/middle-drag pans, wheel zooms to the cursor"] -.->|"Bevy view uniform"| frag
```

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
    headless["Headless run<br/>distill run file --export dir"] --> run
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
