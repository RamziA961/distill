# Architecture

distill turns a mesh into a signed distance field (SDF), runs the user's shader scripts over
it in sequence, and turns the result back into a mesh. It can also start without a mesh,
from an empty field.

This page is the overview. It covers the rules the code follows, the crates, and how a mesh
becomes a model. Each area also has its own page, which explains why it is built the way it
is:

| Area | Covers |
| --- | --- |
| [Voxelizing](architecture/VOXELIZING.md) | From a mesh to a sparse field: the grid, the room around the mesh, bricks and their budget. |
| [Pipelines](architecture/PIPELINES.md) | Scripts, and running the steps over the field. |
| [Exact meshes](architecture/EXACT_MESHES.md) | Exporting a mesh with sharp edges, by asking the steps for distances between the voxels. |
| [Flat and round faces](architecture/FACES.md) | Finding the planes, cylinders and other simple surfaces that a model is made of. |
| [Solids and STEP files](architecture/SOLIDS.md) | Building a solid from those faces, comparing it with the model, and writing it for CAD programs. |
| [Preview](architecture/PREVIEW.md) | Drawing the field, cutting it and measuring it in the 3D view. |
| [App](architecture/APP.md) | The open object, commands, the editor, exports, the command line, the control server and the MCP server. |
| [File formats](architecture/FILE_FORMATS.md) | How saved files can change, and how old ones are brought up to date. |

These pages describe what the code does today and why. They do not explain how each part
works inside, or where it is in the code. The comment at the top of each module and the
[Rust docs](https://ramzia961.github.io/distill/docs/) do that, and
[Developing](DEVELOPING.md#finding-your-way-in-the-code) says where to start. When a change
makes one of these pages out of date, update the page in the same change.
[GLOSSARY.md](GLOSSARY.md) defines the terms.

## Rules

The code always follows these rules, and many design choices depend on them. Only change one
deliberately, and say why in the pull request. The tests in `tests/code` check those about
which part may use which other.

- **Every change to the object goes through `command::run`** as a `Command`, no matter who
  sends it. This way the editor, the keys, the control server and the MCP server can all do
  the same things, and adding a capability means adding one command.
- **Clients hold no logic.** Before it sends a command, the editor only asks for paths and
  what to do about unsaved changes. The MCP server only turns tools into control-server
  calls. If a client reveals that something is missing, add it to the app.
- **Facts are served, never copied.** The types in `distill_protocol` define what the app
  can be asked and what it answers, and both the app and its clients compile them. The
  library's reference is generated from its source. Nothing repeats these facts by hand.
- **The SDF stays on the GPU.** Voxelizing, running the steps and drawing all happen there.
  The field is read back to the CPU only for exporting and measuring.
- **A change reruns every step from the voxelized mesh.** The mesh itself is voxelized again
  only when its grid has to change, or when more or less of the field has to be held. Only
  the result and the previewed step's output are kept. Any other step's output is computed
  again when it is read.
- **Sizes are in model units**, which are the mesh's own units. The view scales the model to
  fit. An object can also say how long one unit is in reality. Exported meshes, the sizes
  that the window shows, and lengths that a step gives in a real unit, such as 2 mm, use it.
  When it changes, only models with such a length run their steps again. Scripts always work
  in model units: a value with a unit is converted before the script gets it.
- **Steps are counted from 0** in every command, method and answer. Their default names
  ("step 1", "step 2" and so on) are meant for people, so they start from 1.
- **Scripts share library functions, not copies.** Code that several steps need belongs in a
  documented library function that each of them imports, or in a module of the object if it
  is about that object alone.
- **`distill_protocol`, `distill_settings`, `distill_local` and `distill_mcp` do not use
  Bevy**, and the MCP server reaches the app only over its local socket, although both are
  in one program. A Bevy upgrade therefore affects only `distill` and `distill_bevy`.
- **The editor never waits for the GPU.** Browsers do not allow it, and it would freeze the
  window. Only the command line and the control server may wait, and the control server not
  for long, as it answers on the window's own thread. Work that is shared between threads
  goes through `parallel` in `distill_core`, because browsers have no threads. Work in the
  background that can take longer than a moment uses the functions there that pause, so that
  the page can draw.
- **Nothing in the app depends on `src/ui` except `main.rs`**, which puts the app together.
  The UI uses the object, the commands and the exports, and they work without a window, as
  the command line needs. If one of them has something to tell the user, it returns it or
  sends a message, and the UI shows it.
- **`distill_core`, `distill_script` and `distill_solid` use neither the GPU nor Bevy**, so
  CI can test them on the CPU.

## People and agents

```mermaid
flowchart LR
    person["Person"] --> editor["Editor"]
    agent["Agent<br/>in an MCP client"] --> mcp["distill_mcp"]
    mcp -->|"local socket"| server["Control server"]
    subgraph app["distill"]
        editor --> model["Mesh → SDF → steps → model"]
        server --> model
    end
    model <-->|"voxelize, run steps, draw"| gpu["GPU<br/>the SDF lives here"]
    in["OBJ, STL or glTF mesh<br/>.distill object"] --> model
    model --> out[".distill object<br/>STL, OBJ, glTF, PNG slices"]
```

People work in the app's editor. Agents work through an MCP client, whose MCP server calls
the app's control server. Both change the same open object, which consists of a mesh and a
pipeline of steps. The GPU turns the mesh into an SDF and runs the steps over it.

## Crates

The code is a Cargo workspace of twelve crates, on Bevy 0.20:

```mermaid
flowchart TD
    app["distill<br/>the app"] --> bevy["distill_bevy<br/>Bevy plugins"]
    bevy --> gpu["distill_gpu<br/>GPU passes"]
    bevy --> script["distill_script<br/>script language and library; no GPU"]
    app --> script
    app --> solid
    gpu --> script
    script --> core
    solid["distill_solid<br/>faces, solids, STEP files; no GPU"] --> core
    bevy --> core["distill_core<br/>meshes, fields, objects; no GPU"]
    gpu --> core
    app --> core
    app --> protocol["distill_protocol<br/>methods and commands"]
    app -->|"distill mcp"| mcp["distill_mcp<br/>MCP server"]
    mcp --> protocol
    core --> format["distill_format<br/>versions of saved files"]
    app --> local["distill_local<br/>folders, settings file, finding windows"]
    app --> settings["distill_settings<br/>the user's settings"]
    mcp --> local
    local --> protocol
    mcp --> settings
    local --> settings
    settings --> format
    mcp -.->|"local socket"| app
    gpu -.->|"while building"| build["distill_build<br/>shared by build scripts"]
    script -.->|"while building"| build
    bevy -.->|"while building"| build
```

| Crate | Holds |
| --- | --- |
| `distill`, in `src/` | The app: the window, camera and scene, the open object, the editor, exports, the command line and the control server. |
| `crates/distill_bevy` | One Bevy plugin for each stage of turning a mesh into a model. `DistillPlugins` adds them all. |
| `crates/distill_gpu` | GPU passes written against wgpu, without Bevy: the voxelizer, the script runner, sparse fields, checks on a field, and reading a field back. |
| `crates/distill_script` | The language of the steps, which needs no GPU: compiling scripts and modules, their parameters, changing values and names in their text, and the library of shaders that they import from. The GPU passes and the preview use that library too. |
| `crates/distill_format` | The versions of the files that distill saves, and how old ones are brought up to date. |
| `crates/distill_core` | Plain Rust: geometry, the BVH, the grid, meshing, reading and writing meshes and object files, and measuring a field. |
| `crates/distill_solid` | Finding the flat and round faces of a model, building a solid from them, and writing it as a STEP file for CAD programs. It is a crate of its own because only this needs a library for matrices. The app shows what is in the way of a solid, and does not write one yet. |
| `crates/distill_build` | What the crates' build scripts share, such as making a page of the Rust docs from each shader. It is not part of the app. |
| `crates/distill_protocol` | The types for what the running app can be asked and what it answers, each with a JSON schema. |
| `crates/distill_settings` | What the user can set, the defaults, and how the settings are written. Each place where they can be kept is a `SettingsPlace`: a file, or a browser's storage for the website. |
| `crates/distill_local` | What the app and its clients share because they run on the same computer: the folders that distill uses, the file with the user's settings, and finding windows and connecting to them. What differs between Linux, macOS and Windows is here if both sides need it. The website does not use it. |
| `crates/distill_mcp` | The MCP server, which offers the control server's methods as tools, and opens and chooses windows. The app's program runs it as `distill mcp`. |

## From mesh to model

```mermaid
flowchart LR
    mesh["Mesh"] --> bvh["FieldSource<br/>its triangles, to search"]
    blank["No mesh"] --> bvh
    bvh --> vox["VoxelizedSdf<br/>the mesh as a field,<br/>or an empty one"]
    vox --> sdf["SdfData<br/>the steps' result"]
    sdf --> preview["Preview<br/>drawn on the GPU"]
    sdf --> readback["Exports, measuring<br/>read back to the CPU"]
```

Each stage is a plugin in `distill_bevy`. It adds a component to the model's entity, and the
next stage waits for that component:

| Plugin | Adds to the entity | Page |
| --- | --- | --- |
| `BvhPlugin` | `FieldSource`, unless the object has no mesh and was already given one | [Voxelizing](architecture/VOXELIZING.md) |
| `VoxelizationPlugin` | `VoxelizedSdf` | [Voxelizing](architecture/VOXELIZING.md) |
| `ScriptPlugin`, `PipelinePlugin` | `SdfData`, which every later stage reads | [Pipelines](architecture/PIPELINES.md) |
| `PreviewPlugin` | A child entity that draws the model | [Preview](architecture/PREVIEW.md) |

### Heavy work on the GPU

Voxelizing, pipeline runs and rough looks happen in Bevy's render world as `RenderJob`s. The
main world puts a request on an entity, the render world records the work, and the outcome
is sent back to the main world.

The shaders for this are compiled the first time that a job needs them, not when the app
starts. The empty scene uses none of them, and compiling them can take seconds. This happens
in the background, and jobs wait for it, so the app goes on drawing.

While work is queued on the GPU, the whole desktop has to wait for it, including other
programs. Each job is therefore split into slabs of about 10 ms, which are spread over
several frames. At most two slabs are on the GPU at once.

The size of a slab is estimated from how long the previous one took. The estimate can be far
off, because steps range from light to very heavy and only the GPU knows how many bricks
they fill. For this reason, the work of steps is also cut into submissions of a fixed size,
whatever the estimate says. A bad estimate then only holds up the desktop for a moment,
whereas a single long submission could make the driver stop the app.
