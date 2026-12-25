# Architecture

distill turns a mesh, or nothing at all, into a signed distance field (SDF), runs user
shader scripts over it in sequence, and turns the result into a mesh.

This page is the overview: the rules the code keeps, its crates, and how a mesh becomes a
model. Each area has a page of its own, with why it is built as it is and where its code is:

| Area | Covers |
| --- | --- |
| [Voxelizing](architecture/VOXELIZING.md) | From a mesh to a sparse field: the grid, the room around the mesh, bricks and their budget. |
| [Pipelines](architecture/PIPELINES.md) | Scripts, and running the steps over the field. |
| [Preview](architecture/PREVIEW.md) | Drawing the field, cutting it and measuring it in the 3D view. |
| [App](architecture/APP.md) | The open object, commands, the editor, exports, the command line, the control server and the MCP server. |

These pages say what the code does today and why, not how each part works inside: that is in
each module's opening `//!` comment. Update them in the change that alters what they say,
and add a row to [CHANGELOG.md](CHANGELOG.md). [GLOSSARY.md](GLOSSARY.md) says what the
terms mean.

## Rules

What the code keeps true. Each is a reason something is done the way it is; change one only
on purpose, and say so in the change log.

- **Every change to the object goes through `command::run`**, as a `Command`, whoever sends
  it. So the editor, the keys, the control server and the MCP server can all do the same
  things, and a new capability is one new command.
- **Clients hold no logic.** The editor only asks for paths and about unsaved changes before
  sending a command; the MCP server only turns tools into control-server calls. A gap found
  through a client is filled in the app.
- **Facts are served, never copied.** What the app can be asked and answers are
  `distill_protocol`'s types, which the app and its clients both compile; the library's
  reference is made from its source. Nothing restates them by hand.
- **The SDF stays on the GPU.** It is voxelized, run through the steps and drawn there, and
  is read back to the CPU only to export or measure.
- **A change reruns every step from the voxelized mesh**, which is voxelized again only when
  its grid, or how much of the field it holds, has to change. Only the result is kept, and
  the previewed step's output; the rest are computed again when read.
- **Sizes are in model units**, the mesh's own, everywhere but the view, which scales the
  model to fit.
- **Steps are counted from 0** in every command, method and answer (their default names,
  "step 1" and on, are for people).
- **Scripts share library functions, not copies.** What steps have in common is a documented
  function in the library that each imports.
- **`distill_protocol` and `distill_mcp` use no Bevy**, and the MCP server reaches the app
  only over HTTP, so a Bevy upgrade touches only `distill` and `distill_bevy`.
- **The editor never waits for the GPU**, which a browser does not allow and which stops
  frames; only the command line and the control server may. Work shared between threads goes
  through `distill_core`'s `parallel`, as a browser has none.
- **`distill_core` uses no GPU**, so it is tested on the CPU in CI.

## People and agents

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
    in["OBJ, STL or glTF mesh<br/>.distill object"] --> model
    model --> out[".distill object<br/>OBJ, STL, PNG slices"]
```

A person works in the app's editor; an agent works through an MCP client, whose MCP server
calls the app's control server. Both change the same open object: a mesh, turned into an SDF
on the GPU, and the pipeline of steps run over it.

## Crates

The code is a Cargo workspace of six crates, on Bevy 0.20:

```mermaid
flowchart TD
    app["distill<br/>the app"] --> bevy["distill_bevy<br/>Bevy plugins"]
    bevy --> gpu["distill_gpu<br/>GPU passes, WESL library"]
    bevy --> core["distill_core<br/>meshes, fields, objects; no GPU"]
    gpu --> core
    app --> core
    app --> protocol["distill_protocol<br/>methods and commands"]
    mcp["distill_mcp<br/>MCP server"] --> protocol
    mcp -.->|"HTTP"| app
```

| Crate | Holds |
| --- | --- |
| `distill`, in `src/` | The app: the window, camera and scene, the open object, the editor, exports, the command line and the control server. |
| `crates/distill_bevy` | One Bevy plugin per stage of turning a mesh into a model. `DistillPlugins` adds them all. |
| `crates/distill_gpu` | GPU passes against wgpu, with no Bevy: the voxelizer, the script runner, sparse fields, checks of a field and reading one back; and the shared WESL modules. |
| `crates/distill_core` | Plain Rust: geometry, the BVH, the grid, meshing, reading and writing meshes and object files, and questions about a field. |
| `crates/distill_protocol` | What the running app can be asked and what it answers, each type with a JSON schema. |
| `crates/distill_mcp` | The MCP server, which turns the control server into tools. No state. |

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

Each stage is a plugin in `distill_bevy` that gives the model's entity a component, which
the next one waits for:

| Plugin | Gives the entity | Page |
| --- | --- | --- |
| `BvhPlugin` | `FieldSource`, unless it has no mesh and was given one | [Voxelizing](architecture/VOXELIZING.md) |
| `VoxelizationPlugin` | `VoxelizedSdf` | [Voxelizing](architecture/VOXELIZING.md) |
| `ScriptPlugin`, `PipelinePlugin` | `SdfData`, which everything after reads | [Pipelines](architecture/PIPELINES.md) |
| `PreviewPlugin` | A child that draws it | [Preview](architecture/PREVIEW.md) |

### Heavy work on the GPU

Voxelizing, pipeline runs and rough looks happen in Bevy's render world, as `RenderJob`s:
the main world puts a request on an entity, the render world records it, and what came of it
comes back to the main world.

While work is queued on the GPU the whole desktop waits for it, other programs too. So a job
is split into slabs of about 10 ms, spread over frames, with at most two on the GPU at once.

A slab's size is guessed from how long the last took, and a guess can be far off: steps
range from light to very heavy, and only the GPU knows how many bricks they fill. So steps'
work is also cut into submissions of a fixed amount, whatever the guess. A wrong one then
holds the desktop up for a moment, where one long submission would have the driver stop the
app.

Code: `crates/distill_bevy/src/render_jobs.rs` and `crates/distill_bevy/src/slabs.rs`.
