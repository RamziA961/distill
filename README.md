# distill

distill turns triangle meshes into signed distance fields (SDFs) on the GPU, with the goal of
modifying them with user-written shader scripts and turning the result back into a mesh.

**Status:** early development. Today it loads an OBJ mesh, voxelizes it into a 256³ SDF with a
compute shader, renders the SDF by raymarching inside Bevy, and exports it as an OBJ or STL
mesh. A user script runs on the SDF before it is drawn and exported. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the current and target
architecture.

## Requirements

- [mise](https://mise.jdx.dev) for the pinned Rust toolchain and dev tasks. Without mise, use
  the Rust version named in `mise.toml` with rustup.
- [Git LFS](https://git-lfs.com), which stores the example meshes and objects. Install it,
  run `git lfs install` once, and clone as usual; in a clone made without it, run
  `git lfs pull`.
- A GPU with Vulkan, Metal or DirectX 12 support.
- On Linux, Bevy's system libraries. On Debian or Ubuntu:

  ```sh
  sudo apt-get install libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev pkg-config
  ```

  Other distributions are listed in
  [Bevy's Linux dependencies](https://github.com/bevyengine/bevy/blob/main/docs/linux_dependencies.md).

## Getting started

```sh
mise install       # Rust toolchain with clippy and rustfmt
mise run run       # build and run with developer overlays
```

The app works on one object at a time: a mesh and the pipeline run on its SDF. It starts
with nothing open: import a mesh, such as the examples in `assets/models`, or open an object
with the buttons at the top of the Pipeline window. A file named on the command line, an
object or an OBJ mesh, opens at startup: `mise run run -- assets/models/cow.obj`. `assets/objects/cow.distill.ron` is an example
object: the cow with two steps, grow and ripple.

A pipeline is a list of steps, each a script, run in order: each step reads what
the one before wrote. A script is a WESL function `fn sdf(p: vec3<f32>, d: f32) -> f32`
that returns the new distance at `p` given the old one, `d`; its `override` declarations
are its parameters. Changing a step reruns the pipeline from that step.

Build the pipeline in the Pipeline window: add a step to get a new blank script, select a
step to edit its script or rename it, and switch steps off, move them, remove them, or
preview the model as any step leaves it (👁). The examples in `assets/scripts` show what
scripts can do. Scripts import what they need from the `distill` library: shapes and ways
to combine, hollow and cut them (`distill::sdf`), ways to turn, mirror, repeat, twist and
bend shapes or the model itself (`distill::space`), noise (`distill::noise`), and reading
and smoothing the field (`distill::script`, whose opening comment shows a whole script).

The view-mode dropdown in the toolbar at the top of the 3D view picks how the raymarched
model is shown: its shaded surface (☀ Shaded), or a step-count view (🔥 Step count) of
every ray through the model's grid, hit or not, coloured by how many times it sampled the
field, from blue for few to red for 128 or more.

The buttons at the top of the Pipeline window open an object, imports an OBJ mesh as a new object with an
empty pipeline, and saves. An object file (`.distill.ron`) holds the mesh, the pipeline and
the source of every script it runs, so it opens anywhere with nothing else; it is RON text,
with the scripts and the mesh written line by line. Scripts and pipelines are saved only
inside objects. The window's title marks unsaved changes with `*`, and opening another
object, importing or closing the window with unsaved changes asks first.

Script edits run a moment after you stop typing. If a script does not compile, its error is
shown with its line marked, and the last version that did keeps running. The buttons at the
end of the script's row dock the panel on the left or right, beside the 3D view, or float
it as a window to drag anywhere over the scene. Script files end in `.distill.wesl`, as
Bevy loads plain `.wesl` files as shaders.

| Task | What it does |
| --- | --- |
| `mise run run` | Run with developer overlays (FPS counter, wireframes, axis gizmos) |
| `mise run run-release` | Optimized build without developer overlays |
| `mise run fmt` | Format all code |
| `mise run lint` | Check formatting and run clippy with `-D warnings`, with and without developer overlays |
| `mise run lint-dev` | Check formatting and run clippy with every feature |
| `mise run lint-release` | Run clippy without developer overlays |
| `mise run test` | Run tests |
| `mise run ci` | Everything CI runs |

Some tests run on a GPU. Without one they print a note and pass; set
`DISTILL_REQUIRE_GPU=1` to make a missing GPU fail them instead. CI has no GPU, so run them
locally before opening a pull request that touches GPU code.

The FPS overlay waits for the display's refresh like every frame does. To see what a
frame really costs, run with `DISTILL_NO_VSYNC=1`, which draws frames as fast as they can
be drawn.

## Controls

| Input | Action |
| --- | --- |
| Left-drag | Orbit around the model |
| Right-drag, middle-drag or Shift + left-drag | Pan |
| Wheel | Zoom towards the point under the cursor |
| Ctrl + O | Open an object |
| Ctrl + S | Save the object; Ctrl + Shift + S saves it under another name |
| Ctrl + E | Mesh the SDF and save it as OBJ and STL in a new folder, `temp/export-NNN` |
| Ctrl + Shift + E | Save the SDF as PNG slices in a new folder, `temp/snapshot-NNN`, showing the type picked beside the Export slices button |
| F | Frame everything shown |
| Numpad 1, 3, 7 | Front, side and top views |
| ? | Show or hide the list of controls |

Every action also has a button: the file and export actions in the Pipeline window, the
views and the list of controls in the toolbar. Ctrl is ⌘ on a Mac.

`temp/` is in the folder the app runs from, the repository when started with `mise run run`.

The mouse moves the camera only over the 3D view, away from the editor's windows; a drag
that starts there goes on over a window. Single keys (F, the numpad) also work only over
the 3D view. While a field in the panel has the keyboard, single keys and ? go to it, not
to the app; click outside the panel to give them back.

## Cargo features

| Feature | Default | Effect |
| --- | --- | --- |
| `distill-dev` | Yes | FPS overlay, wireframes, axis gizmos, and reloading files changed outside the app |
| `trace` | No | Bevy tracing spans for profiling, for example with Tracy |
| `remote` | No | A control server on localhost:15702 for driving the app from outside; see below |

## Control server

Built with the `remote` feature (`mise run run-remote`), the app answers Bevy's remote
protocol, JSON-RPC over HTTP on localhost:15702, so a script or a coding agent can drive
it. Anything on the machine can then change the app, so it is never on by default.
`scripts/brp` calls a method and prints its result (it needs `curl` and `jq`):

```sh
scripts/brp distill/status                           # the object, its sizes, its steps and their errors
scripts/brp distill/status '{"scripts": true}'       # with each step's script
scripts/brp distill/action '{"action": "FrameAll"}'  # any keymap action, by name
scripts/brp distill/camera '{"yaw": 0, "pitch": -0.5}'
scripts/brp distill/screenshot                       # the window as a PNG in temp/
scripts/brp distill/render '{"subject": "both"}'     # the models alone, framed, as a PNG in temp/
scripts/brp distill/view '{"section": {"enabled": true, "axis": "x", "position": 0.5}}'
scripts/brp distill/measure '{"extents": [{"min": [null, 0.12, null]}], "points": [[0, 0.1, 0]]}'
```

A render draws the result, the source mesh or both from a camera of its own, framed on
them, without the editor, gizmos or the other model; the app's camera does not move.
`distill/view` sets how the preview draws the result, and the section that shows its
inside, which a render shows too. `distill/measure` gives positions on the model as the
pipeline, or a chosen `step`, leaves it, in model units: the box around the solid within
each region (sides left out are open, so `{"min": [null, 0.12, null]}` is everything above
y = 0.12), every place each ray crosses the surface (so the thickness of each wall it
passes through), and the distance at points, negative inside.

`distill/command` does what the pipeline window and the file buttons do, with nothing left
to ask: every path is given and nothing unsaved is lost unless asked. It answers with what
it did, or with why it could not as an error. Steps are counted from 0.

```sh
scripts/brp distill/command '{"command": "open", "path": "assets/objects/cow.distill.ron"}'
scripts/brp distill/command '{"command": "add_step", "name": "twist", "script": "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }"}'
scripts/brp distill/command '{"command": "set_value", "step": 0, "name": "amount", "value": 0.1}'
scripts/brp distill/command '{"command": "export_mesh", "dir": "out"}'  # answers with the files written
```

The commands, their fields and what each does are defined, with their JSON schemas, in
`crates/distill_protocol`, which the app and its clients share: see
[its `Command`](crates/distill_protocol/src/command.rs). So are every method's parameters
and answers.

Bevy's own methods, such as `world.query` and `world.get_resources`, work too.

### MCP server

`crates/distill_mcp` is an MCP server over stdio that turns the control server into tools
for an MCP client: `status`, `render` and `screenshot` (sent as images), `view`,
`measure`, `camera`,
and one tool per command, described by the schemas `distill_protocol` generates from the app's own types. A
command that changes the object answers once the change has run, with the status beside
its outcome, and an export, a render or a measurement first waits for every change
before it; the status
tool can wait too. The library modules scripts import are its resources, at
`distill://library/<module>`, each with its functions' signatures, docs and how to call
them, so a model reuses them rather than writing its own. Beside them it serves modelling
guides, `distill://skill/modelling` and `distill://skill/recipes`: how to plan, build and
check a model as a pipeline of steps, from `crates/distill_mcp/skill/`. It holds no state and does nothing the app does not: each tool is a call to the running app,
which must be started with the `remote` feature. `.mcp.json` registers it for Claude Code
in this folder; other clients run `cargo run --quiet --package distill_mcp` from it.

## License

MIT. See [LICENSE](LICENSE).
