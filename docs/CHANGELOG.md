# Change log

Each change to distill's architecture, newest last, as it was when made. Paths and names
here may no longer exist; [ARCHITECTURE.md](ARCHITECTURE.md) says what is true now. A row
says what changed and where, in a sentence or two; test-only changes and small fixes get
none.

| Date | Change |
| --- | --- |
| 2026-12-07 | Baseline recorded at `57c2a47`. Target set: mesh to SDF to script steps to mesh. |
| 2026-12-07 | Added `distill_core`. The BVH moved there and now splits spatially and rejects empty meshes. |
| 2026-12-07 | Added `SdfGrid` to `distill_core`: the voxelizer and the raymarcher read the same grid, so the SDF is drawn where it was sampled. |
| 2026-12-08 | Rewrote the raymarcher: it draws the cuboid's back faces so it works from inside, writes the surface's depth and reads the camera from Bevy's view uniform. |
| 2026-12-08 | `distill_core` meshes an SDF with naive surface nets and writes OBJ and binary STL; the E key exports every computed SDF to `temp/`. |
| 2026-12-08 | Added `distill_gpu`: a wgpu voxelizer writing a 3D storage texture, a blocking readback and the shared WGSL modules, imported as `distill::...`. |
| 2026-12-08 | The app voxelizes with `distill_gpu` in Bevy's render world, into the texture the raymarcher samples, so the SDF no longer goes to the CPU and back. Removed `bevy_app_compute`. |
| 2026-12-08 | Upgraded Bevy from 0.17 to 0.20 (wgpu 30, naga 30, glam 0.33). Shaders are now WESL modules, which `distill_gpu` compiles with the `wesl` crate. |
| 2026-12-08 | The voxelizer takes the sign from generalized winding numbers, with a dipole per BVH node, so signs are right on meshes with holes and self-overlaps. |
| 2026-12-08 | Added headless tests that run the app's plugins on a GPU without a window. |
| 2026-12-08 | CI no longer runs the GPU tests: on Mesa's software Vulkan driver the headless tests crashed intermittently. |
| 2026-12-08 | Added `distill_bevy`, holding the BVH and voxelization plugins and the raymarcher. The app keeps the window, camera and scene, and writes meshes and slices through its `OutputPlugin`. |
| 2026-12-08 | Added a script runner to `distill_gpu`: a WESL `fn sdf(p, d) -> f32` run once per voxel, its `override` declarations its parameters. Example scripts are in `assets/scripts`. |
| 2026-12-08 | The app runs a script on each mesh's SDF, with a plugin and component per stage, added by `DistillPlugins`. Scripts are `.distill.wesl` assets that keep the last version that compiled. |
| 2026-12-08 | Script compile errors carry their line and column in the script. |
| 2026-12-08 | Added the script editor, an egui panel (`bevy_egui`, in the app only) that edits a script with its syntax coloured and its error line marked. |
| 2026-12-08 | Added pipelines: a `Pipeline` asset of steps, each a script with its own values, run in order. A change reruns from the first step that differs, and `SdfData::preview` draws any step's output. |
| 2026-12-08 | The app starts with an empty pipeline, built in a pipeline window that adds, removes, moves, renames, switches off and previews steps. |
| 2026-12-08 | The raymarcher refines a hit to the field's zero crossing and takes normals from a tricubic B-spline of the field, so shading has no facets. |
| 2026-12-09 | Grids are 256 voxels a side by default instead of 128, set by the new `VoxelResolution` resource, so thin parts such as the cow's ears hold together. |
| 2026-12-09 | Objects are files: one `.distill.ron` holds the source mesh and every step with its script's whole source, opened and saved through native dialogs (`rfd`). The preview became a child of its mesh. |
| 2026-12-09 | Voxelizing and pipeline runs share one way of doing render-world work for an entity, `render_jobs`. |
| 2026-12-09 | Snapshots and exports go to a new numbered folder in `temp/` in the folder the app runs from. |
| 2026-12-09 | Added a step-count view, picked through `PreviewView` from a new toolbar over the 3D view. |
| 2026-12-09 | wgpu is built with its `std` feature, which keeps error scopes per thread; with one stack for every thread, opening an object with steps panicked about half the time. |
| 2026-12-09 | The raymarcher's shader is split into WESL modules registered as `distill_bevy::raymarch::...`. |
| 2026-12-09 | Added a section view: `SectionView` cuts every preview with a plane, drawn as a `SectionPlane` showing the field across it. A key below the 3D view shows the view's colours. |
| 2026-12-09 | The camera orbits the model with the mouse (`OrbitCamera`) instead of flying with a captured cursor. |
| 2026-12-09 | One keymap, `keymap::KEYMAP`, lists every action and its keys; keys and buttons both send an `Action`. |
| 2026-12-09 | Added a control server behind the `remote` feature: Bevy's remote protocol on localhost:15702 with `distill/` methods, called from the shell with `scripts/brp`. |
| 2026-12-09 | Added `Command`: everything done to the object as data, carried out in one place, `command::run`, for the editor and the control server's `distill/command` alike. |
| 2026-12-09 | Added `crates/distill_mcp`, an MCP server over stdio that calls the control server, registered in `.mcp.json`. |
| 2026-12-10 | Target: a slicer for resin printers in millimetres, and `command::run` at the centre of every client. |
| 2026-12-10 | Added `crates/distill_protocol`: the control server's methods and `Command`, shared by the app and the MCP server, whose tool schemas are generated from them. The MCP server offers one tool per command. |
| 2026-12-10 | The status gains the model's bounds and grid, each step's parameters and whether the pipeline has settled; the MCP server answers a command once it has. |
| 2026-12-10 | Added `distill/render`, which draws the result, the source or both from a camera of its own, and `distill/view`, both offered as MCP tools. |
| 2026-12-10 | The MCP server runs on `rmcp` and tokio in place of its own JSON-RPC loop. |
| 2026-12-10 | The script library is documented for reuse: `distill_gpu`'s `reference` makes each module's reference from its `///` docs, served by `distill/library` and as MCP resources. |
| 2026-12-10 | The script library grows: more shapes in `distill::sdf`, and the new `distill::space` to rotate, mirror, repeat, twist and bend. |
| 2026-12-10 | The script guide and the MCP server's instructions teach a pipeline of small steps, one job each. |
| 2026-12-10 | The MCP server serves modelling guides at `distill://skill/<name>`, written in `crates/distill_mcp/skill/`, with evals to test them in `skill/evals/`. |
| 2026-12-10 | The model can be measured: `distill_core`'s `Field` answers values, extents and ray crossings on the CPU, through `distill/measure` and the MCP `measure` tool. |
| 2026-12-10 | The Current architecture is split by part, each with a diagram of how its pieces connect and the details in the text. |
| 2026-12-10 | The rules the code keeps are written out, beside the new `EXTENDING.md` and `GLOSSARY.md`; a test checks that every path the docs name exists. |
| 2026-12-10 | The section plane can face any direction, with handles in the editor to slide and tilt it. |
| 2026-12-10 | The editor has a ruler, which finds points on the CPU through a read-back copy of the previewed field. |
| 2026-12-10 | The editor has a thickness gauge beside the ruler. |
| 2026-12-10 | The key shows the model's size and volume, worked out on another thread from a copy read back without waiting for the GPU. |
| 2026-12-10 | `distill/measure` gives the solid's volume when asked. |
| 2026-12-10 | Added a thin-wall view, rulers held to an axis, and the size of the solid a section cuts. |
| 2026-12-10 | Added undo, redo and a history of changes to the steps, noting whether the user or an agent made each. |
| 2026-12-10 | Added the headless run, `distill run FILE --export DIR`; the window's parts of the object plugin moved into `ObjectWindowPlugin`. |
| 2026-12-10 | Exports are named after the object (`cow.obj`, `cow_occ_000.png`). |
| 2026-12-11 | The headless run became a subcommand per job: `distill run FILE --export DIR` is now `distill export FILE DIR`. The `mise run headless` task is gone. |
| 2026-12-11 | Added `distill measure`, and a benchmark of modelling tasks in `assets/benchmark/` checked with it. Measuring moved into `src/measure.rs`, so it is built without the `remote` feature. |
| 2026-12-11 | Added the sign view, an x-ray of the inside: each ray through the grid shaded by how much of it is inside the solid. |
| 2026-12-11 | Each view of the raymarcher is a function in `raymarch::views`, given the fragment's ray from a new `raymarch::ray` module. |
| 2026-12-11 | The grid is a box fitted to the mesh rather than a cube around its longest side, so long and flat models get smaller voxels. |
| 2026-12-11 | The grid leaves the room the steps say they need, from `override reach` in their scripts, and gives more to sides a result comes close to, so a step that turns the model no longer cuts it off. |
| 2026-12-11 | The result is drawn at the centre of the world and no longer moves when the grid grows; the source mesh is drawn beside it only with the `distill-dev` feature. |
| 2026-12-12 | A result that runs on past a side of the grid, such as a ground plane, no longer grows it: the side is reported as cut. |
| 2026-12-12 | Each run measures how steep every field it wrote is, in `distill_gpu`'s new `SteepnessCheck`, and the preview's marches step that much shorter, so a script that scales the field no longer leaves holes. |
| 2026-12-12 | A script's NaN is replaced by its input and infinity by the grid's diagonal, so a script that divides by zero no longer breaks the preview, the mesher or the face check. |
| 2026-12-12 | The preview's step limit is sized from the grid's diagonal, steepness takes the field's gradient, and a field being rewritten is marched as the steepest until its new measure is back. |
| 2026-12-12 | Grown room is cut back to the box the face check counts as near, rather than to the solid's box, so the grid no longer resizes for ever after a step thins a part to nothing. |
| 2026-12-12 | The change log moved here from `ARCHITECTURE.md`, and the Target keeps only what is not built yet: its Control and Crates views, now true, are in the Rules and the Current. |
| 2026-12-12 | The voxelizer fills a grid a slab of layers a frame, each sized to about a tenth of a second from the one before, so a heavy mesh on a fine grid no longer runs past the driver's watchdog and loses the GPU. |
| 2026-12-13 | SDF textures hold half floats in voxels rather than 32-bit floats in model units, halving every field's memory. Shaders round to nearest themselves as they write, so every GPU stores the same, and the steepness measure discounts the rounding. |
| 2026-12-13 | Room follows the result's solid, boxed from its voxels' sign, rather than the values near its surface, so a step whose field is shallow or depends on the grid, such as one squashing the model, no longer grows the grid or grows and shrinks it for ever. |
| 2026-12-13 | Every run computes every step from the voxelized mesh and keeps only the result and the previewed step's output, so a pipeline holds two or three fields however many steps it has. Other steps' outputs are computed again when read. |
| 2026-12-13 | `Field` can read a sparse field, a coarse grid with bricks of fine voxels only near the surface, and answers as the dense field does at the surface. Built on the CPU from a dense field for now. |
| 2026-12-13 | The voxelizer samples the mesh finely only in the 8³ cells near its surface, and elsewhere interpolates each cell's corners, so heavy meshes voxelize faster (the Stanford dragon at 512³ in 3.8 s from 6.1 s). A mesh whose fine cells would pass a brick budget, 256 MiB by default, is voxelized on coarser voxels, and steepness is measured only about the surface, where the field is exact. |
| 2026-12-13 | Script steps read and write sparse fields: each runs at cell corners, gives bricks to cells its corners show near its output's surface, and runs there. The mesh's resolution follows the bricks its steps need: coarser past the budget, and back once they fit. |
| 2026-12-13 | The preview, the checks, exports and measuring read the sparse fields themselves, so no field is written out dense any more. Rays cross cells without bricks in one step. |
| 2026-12-13 | Meshes are voxelized at 512³ by default rather than 256³, as only the voxels near the surface now cost memory; a mesh whose surface would pass the brick budget is voxelized coarser. |
| 2026-12-13 | A step's surface that reaches past its bricks gets bricks in the same run. |
| 2026-12-13 | Each sparse field's counter carries `FieldFlags`: a field that ran out of bricks is not whole and is not read back, and one that ran out or leaked is marched without skipping cells; a run is not settled until its fields are whole. |
| 2026-12-14 | Scripts declare how deep inside the surface they read `d` with `override depth`, as `reach` says how far out; each field, the voxelized mesh's too, holds exact values as far as the step after it reads, so steps read exact values in one run and a mesh is voxelized once. |
| 2026-12-14 | The editor works out a model's size from a sparse field's cells rather than every voxel, so the app no longer keeps a core busy for tens of seconds after each change; rays cross empty cells in one step, the preview's without sampling them, and slices export about ten times faster. |
| 2026-12-14 | A step keeps its input's bricks only where they hold detail too fine for the input's corners, so a step that cuts or moves the surface no longer holds the bricks of every surface before it. A field that leaked past its bricks is measured and meshed voxel by voxel. |
| 2026-12-14 | The voxelizer and the steps prove cells far from the surface by each part of a cell from its nearest corners, and a closed mesh no longer has seams ruled out, so they give fewer bricks: a quarter to a third fewer on the emboss benchmark. |
| 2026-12-15 | The status says where a field is not exact: each step that leaked past its bricks after its rounds, and a grid voxelized coarser than set to fit the brick budget. |
| 2026-12-20 | A rough look at the steps' result, the mesh and steps at cells' corners alone over the largest box the grid may take, fits the grid before the mesh is voxelized, so a step that grows or moves the model needs no `reach` for room and the mesh is voxelized once. |
| 2026-12-20 | `ARCHITECTURE.md` keeps only what the code does: the Target is dropped, and the room, voxelizing and measuring parts leave how they work to their modules. |
| 2026-12-20 | How far each step reads its input is measured, by the rough look and checked by every run, and kept per entity in `StepReads`; scripts no longer declare `override reach` or `override depth`, and the status drops `grown`. |
| 2026-12-23 | Voxelizing, runs and rough looks are spread over frames in slabs of about 10 ms (`slabs.rs`), so the desktop keeps drawing meanwhile. Runs write fields nothing shows, which replace the shown ones once done, one run at a time; spare fields are reused, and let go of once settled, so memory does not grow with the steps. |
| 2026-12-23 | The window is drawn ten times a second while nothing changes (`src/pace.rs`), rather than at every refresh. |
| 2026-12-24 | GPU memory is given back after a resize: the app takes it in small blocks (`src/gpu.rs`), each step is recorded in one compute pass, as wgpu keeps every pass's command buffers, and the old grid's preview is let go of once replaced. |
| 2026-12-24 | A second, closer look follows the rough one, over the box where it found a surface, so a part thinner than its cells no longer has the mesh voxelized three times. |
| 2026-12-24 | Room no longer costs detail: it adds whole cells around a grid whose voxels are sized by the mesh alone (`SdfGrid::grown`). A mesh voxelized again for other room or a deeper band copies the bricks it held and samples only the rest. |
| 2026-12-24 | A step's GPU pipelines are built once and kept while its script and values stay the same (`steps.rs`), so an edit builds only the steps it changes, not every step on every run and rough look. |
| 2026-12-24 | Large modules are split by concern, such as a run's recording, fields and counts (`pipeline/`), the grid's budget and room (`voxelization/`), and the editor's and control server's parts. The overview keeps the rules and crates, with a page per area in `docs/architecture/`, and the README's guides are docs of their own. |
| 2026-12-24 | A script reads its values from a uniform rather than having them built into its GPU pipelines (`parameters.rs`), so a new value builds nothing and dragging one is as quick the first time as the next. A parameter WGSL needs as a constant is still built in. |
| 2026-12-24 | An object can start with no mesh, in a work box that stands in for one's bounds (`source.rs`), from a field that is the same everywhere (`blank.rs`). Its files are in format 2; those with a mesh stay in 1. |
| 2026-12-24 | Every command opens the window unless `--headless` is given, which `export` and `measure` now need to run without one. Added `distill new` and `distill open`, which replaces `distill FILE`; a job's steps moved from `headless.rs` to `job.rs`. |
| 2026-12-24 | `distill/render` frames the solid rather than the mesh's bounds or the work box, and takes a `region` to look closely at one part. The grid's outline is a child of the preview (`GridOutline`), so renders leave it out. |
| 2026-12-24 | The modelling guide is split into pages (`guides.rs`): one read before any modelling, with the coordinates and what every model needs, and others it lists by when to read them. The recipes are pages by kind. |
| 2026-12-24 | The front view looks from +Z and the side view from +X, as the modelling guide has models face, where they looked from -X and +Z. The source mesh is drawn along -X from the result, still on its left. |
| 2026-12-24 | The MCP server answers a command with its outcome and what went wrong (`reply.rs`) rather than the whole status, which `status` still gives. |
| 2026-12-24 | Measuring can answer with the solid's shape as a whole (`distill_core`'s `shape.rs`): its pieces, what it rests on, and its size from bottom to top. |
| 2026-12-24 | The MCP server has a `guide` tool that reads the modelling guides and the script library, for agents that cannot read resources. |
| 2026-12-24 | The scene is lit by three lights from set directions (`lighting.rs`) in place of a point above the origin; the toolbar can have them follow the camera. A render is lit from its own camera unless asked for the scene's lights. |
| 2026-12-24 | A `PipelineStep` holds a `StepKind`: a script with its values, or a built-in `Operation`, for steps that are not scripts. The first, `TrueDistances`, measures a field's distances again from its own surface. Commands, the status and pipeline files name it, and an object with one is written in format 3. |
| 2026-12-25 | A step's GPU work is a `StepWork`, a list of dispatches recorded any part at a time, so runs and rough looks are cut into short submissions within a step, not only between steps. |
| 2026-12-25 | `GridRoom` also holds the whole input of each step that needs its input's surface, as `TrueDistances` does. |
| 2026-12-25 | The editor is laid out in `src/editor/layout.rs`, in place of `panel.rs`: a top bar for the object, a pipeline panel on the left and a script panel along the bottom. The Pipeline window, and docking or floating the script panel, are gone. |
| 2026-12-25 | The script editor can move to a second window (`src/editor/layout/script_window.rs`), drawn by a camera, an egui context and a schedule of its own. |
| 2026-12-25 | The 3D view has a floor and a background (`src/scene.rs`), each a material of the app's own, as Bevy's grid would bring its developer tools into every build. |
| 2026-12-25 | A view cube in the 3D view's corner (`src/editor/view_cube.rs`) turns the camera. It and the view keys send a `Turn` (`src/camera/turn.rs`), which swings the camera round rather than jumping. |
| 2026-12-25 | The window shows the source mesh in place of the result (`src/source_view.rs`), in every build, where it was drawn beside it in developer builds. Bevy's FPS overlay is gone, and its UI crates with it: the top bar gives the frame rate. |
| 2026-12-25 | A forecast (`pipeline/forecast.rs`) counts the bricks steps would take at cells' corners alone, on the grid they would run on, so the mesh is voxelized once at a resolution they fit at, in place of finding it by voxelizing and running at one after another. |
| 2026-12-25 | One component, `Fitting` (`pipeline/fitting.rs`), takes a grid through its look and its forecast in rounds, where the room, the resolution and the mesh's band were each changed by systems of their own. A round is finished though the steps change, so the grid follows a value dragged. |
| 2026-12-25 | Meshes are read by `distill_core` (`mesh/obj.rs`, `mesh/stl.rs`), which also works out the normals the source mesh is shaded by, in place of `bevy_obj`. An imported STL is kept in the object as OBJ text. |
| 2026-12-25 | glTF scenes are imported as one mesh by a reader of our own (`mesh/gltf.rs`), as the `gltf` crate, which Bevy's loader uses too, panics on some broken files. |
| 2026-12-25 | Exporting in the app opens an Export panel (`src/output/panel.rs`), which asks for a format and a place before it sends the command. `export_mesh` takes a format; `export_slices` no longer defaults to a kind picked in the editor. |
| 2026-12-25 | The editor no longer waits for the GPU, as a browser does not allow it: whether it takes a script is asked each frame (`building.rs`), and the Export panel reads the result back and writes it without holding up frames. Threads are started through `distill_core`'s `parallel.rs`, which does without where there are none. |
| 2026-12-25 | The app builds for a browser and runs in one with WebGPU, though not yet with files. Bricks hold 32-bit floats there, as wgpu cannot yet ask a browser to write half floats from shaders; elsewhere they stay half floats (`format.rs`). |
| 2026-12-25 | In a browser, objects and meshes are opened by upload, and saved and exported by download. All the app's reading and writing of the user's files goes through `src/files.rs`, which has one half for disk and one for a browser. |
| 2026-12-25 | A web page for the app, in `web/`, built by Trunk. A `web` profile and `wasm-opt` make it small to download. |
| 2026-12-25 | Slices are written as one zip everywhere, not only in a browser. `distill export --unzipped` and `unzipped` in `export_slices` still write a folder of images. |
| 2026-12-25 | `distill export` and `export_mesh` write one file, an STL unless asked for an OBJ, in place of both. |
| 2026-12-25 | The script library has patterns to texture a surface with (`distill::pattern`), each a height from 0 to 1, and ways to lay flat ones on a model. |
| 2026-12-25 | Object files are `.distill` zips, holding the steps as `object.ron` and the mesh as `mesh.glb`, in place of one RON text file with the mesh as OBJ. The format moved to `distill_core::object`. `.distill.ron` files no longer open. |
| 2026-12-25 | Removed `.pipeline.ron` files, which the app never opened: steps are saved only in objects. |
| 2026-12-25 | On desktop, a copy of unsaved changes is kept while there are any (`src/recovery.rs`), and offered at the next start after a crash. It meets the open object only through `Drafts`. |
| 2026-12-26 | Unsaved changes are kept in a browser too, in IndexedDB. The rules for copies are shared (`store.rs`), and only where they are kept differs (`Place`). |
| 2026-12-26 | Steps come ready made (`src/ready_made.rs`): scripts in `assets/steps` whose comments say what they do and what their values start at for the model. One searchable window, with pictures, adds these, the built-in ones and blank scripts, in place of two buttons. |
| 2026-12-26 | `distill::sdf` has a prism with any number of sides, a wedge and a tube, all true distances. |
| 2026-12-26 | Nine shapes come as ready-made steps, each a union, subtraction or intersection with the model. A script names a value's choices with `@choices(…)`, shown as a list, and the window for adding a step has categories. |
| 2026-12-26 | What needs no answer, such as what an export wrote, is a faint, coloured notice at the top left of the 3D view that goes by itself. Unsaved changes left by a crash are told of once that way, not asked about, and the last ten stay in a Restore menu. |
| 2026-12-26 | A value lives only in its script: the panel, undo and `set_value`, which now sets several at once, change the number in its text (`distill_gpu::written`). A script that differs only in such numbers keeps its pipelines without compiling. |
| 2026-12-26 | The library's functions are parsed from its modules (`shaders/reference.rs`), each with examples in its `///` docs that the tests compile. The script editor lists them beside the script (`src/editor/layout/functions.rs`), and the reference for agents is made from the same list. |
| 2026-12-26 | Four more ready-made steps: Mirror, Offset, Smooth and Bend. The library's `blur` averages a ball rather than seven points, and its `bend` makes a true arc. |
| 2026-12-26 | Eight ready-made steps that texture a surface, in a category of their own. Starting values can be worked out from the model's `width`. |
| 2026-12-26 | A ready-made lattice: an outer wall with rods, a gyroid or a honeycomb inside, from a new library module, `distill::lattice`. The advice on printing is a modelling guide of its own. |
| 2026-12-26 | A script guides its values with `@min`, `@max` and `@nudge`, which the panel's fields and `set_value` keep to. The script itself may hold any value. |
| 2026-12-26 | A ready-made Voronoi web: round strands along the surface with irregular holes between, closed where a part is too narrow for one. It is made with `web`, new in `distill::lattice`. |
| 2026-12-26 | `measure` tells of the spaces closed up in a solid, found as its pieces are. The library can raise a flat outline, lay shapes along a curve and wrap a pattern on an egg, which four of the ready-made surfaces use. |
| 2026-12-26 | A second built-in step, `remove_crumbs`, removes loose pieces, those of under a hundredth of the largest. It leaves the field as it was, but for near what it removes, where it measures the distance to what is left. |
| 2026-12-27 | Built-in steps can have values, held in the step as `BuiltIn` and set, shown and saved as a script's are. `remove_crumbs` has the first: `percent`, how large a piece must be to stay. |
| 2026-12-27 | Every window has the control server, on a local socket of its own instead of a network port, so the `remote` feature is gone. Bevy's own methods can no longer be called, and `scripts/call` replaces `scripts/brp`. |
| 2026-12-27 | The MCP server is part of the app, as `distill mcp`, instead of a program of its own. It opens a window if there is none, and lets an agent choose between several with the `windows` tool. |
| 2026-12-27 | Object files have a way to bring older formats up to date (`distill_format`), and newer ones are refused with a request to update distill. |
| 2026-12-27 | A page in the app explains how to connect an agent, with the request or the settings to copy for any MCP client (`connect.rs`). |
| 2026-12-27 | The user's settings are kept in `settings.json`, which all windows and MCP servers read. The first two turn off agents and limit how many windows they can open. |
| 2026-12-27 | Agents and scripts no longer replace files that they did not write, unless the command has `overwrite`. One `Writer` decides this for saving and exporting. |
| 2026-12-27 | `distill_local` has what the app and its clients share on one computer: the folders for distill's files, now all in one module, the settings and the connection. `distill_protocol` is only what they say to each other. |
| 2026-12-27 | The status names the faces of the grid past which a part may be missing. Answers to agents give this, and other things that may be wrong with the model, as short warnings that name the guide to read. |
| 2026-12-27 | The window's look is in `src/theme.rs`: colours by meaning, text sizes, spacing, and the parts that panels and dialogs are built from. A test fails if a colour or text size is written anywhere else. |
| 2026-12-27 | How objects and settings are written is in `format` modules, with one for each format. The types that the app works with are no longer the file format. |
| 2026-12-27 | A model can have a size in reality. The object keeps it as the length of one model unit and the unit that the user chose. Exported meshes and the sizes that the window shows use it, and everything else stays in model units. |
| 2026-12-27 | Meshes can be exported as glTF, in metres, and an imported glTF has a size from the start. An OBJ is in the unit that the user chose. The Export panel says which unit a file will be in, and answers to agents say it too. |
| 2026-12-27 | The value of a parameter can have a unit, such as `@unit(mm)`, which is chosen beside its field. A length in a real unit stays the same when the size of the model changes, and one in model units grows with it. The script always gets model units. |
| 2026-12-28 | If the app starts with nothing to open, a dialog (`src/start.rs`) offers to open an object, start a blank one or import a mesh. It stays away if a crash left changes behind that the user has not been told about. |
| 2026-12-28 | Three example objects come with the app (`src/examples.rs`), and open as copies from the dialog at the start. |
| 2026-12-28 | The web page says why the app cannot run or has stopped (`web/start.mjs`): advice that suits the browser, or the description of an error that the GPU reported (`src/gpu.rs`). |
| 2026-12-28 | The web page stays covered until the app tells it that its first complete picture is drawn (`src/gpu.rs`, `web/start.mjs`). |
