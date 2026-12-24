# distill

distill reshapes 3D models for printing. It turns a triangle mesh into a signed distance
field (SDF) on the GPU, runs a pipeline of small shader scripts over it, each one a step
such as growing, hollowing, cutting or adding a shape, and turns the result back into a
mesh, or into PNG slices for a resin printer.

**Status:** early development. It opens OBJ meshes and exports OBJ and STL meshes and PNG
slices; the slicer for resin printers is still to come.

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
mise install                                      # Rust toolchain with clippy and rustfmt
mise run run -- assets/objects/cow.distill.ron    # build and open the example object
```

The example is a cow with two steps, grow and ripple. The result is drawn in the middle,
and the source mesh beside it, with the default `distill-dev` feature. Select a step in the Pipeline window to edit
its script, which reruns a moment after you stop typing, and press Ctrl + E to export the
result as a mesh.

Started with no file, the app opens empty: import a mesh, such as those in `assets/models`,
or open an object, with the buttons at the top of the Pipeline window.

## Using distill

### Objects and pipelines

The app works on one object at a time: a mesh and the pipeline run on it, saved together
in a `.distill.ron` file with the source of every script, so it opens anywhere. The
window's title marks unsaved changes with `*`, and the app asks before losing them.

A pipeline is a list of steps run in order, each reading what the one before left. In the
Pipeline window you add, rename, reorder, switch off and remove steps, and preview the model
as any step leaves it (👁). Changing a step reruns the pipeline from that step.

Undo and Redo, below the steps, take back and put back changes to the steps, their scripts
and their values. History lists every change since the object was opened, marking those an
agent made; click one to go back, or forward, to just after it.

Sizes are in model units, the mesh's own. The grid is 512³ voxels over the mesh, or coarser
for a mesh whose surface would take more than the brick budget or whose result reaches far
past it, so details thinner than
about two voxels are lost.

### Scripts

A step's script is a WESL function that returns the new distance at a point `p`, given the
distance `d` the steps before left there, negative inside the solid. Its `override`
declarations are its parameters:

```wgsl
override amount: f32 = 0.05;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amount;  // grows the model by `amount`
}
```

Scripts import what they need from the `distill` library: shapes and ways to combine,
hollow and cut them (`distill::sdf`), ways to turn, mirror, repeat, twist and bend shapes or
the model (`distill::space`), noise (`distill::noise`), and reading and smoothing the field
(`distill::script`). The examples in `assets/scripts` show what they can do. A script that
does not compile shows its error with the line marked, and its last version that did keeps
running. The script panel docks on either side of the 3D view or floats over it.

### Looking inside and measuring

The toolbar at the top of the 3D view holds the tools for inspecting the result:

- **View mode** (☀): the shaded surface; a thin-wall view (⚠) marking walls thinner than
  the thickness set beside it, such as a printer's thinnest wall, red where thinnest; or a
  step-count view (🔥) colouring each ray by how many times it sampled the field, to see
  where drawing is costly; or a sign view (👁), an x-ray shading each ray by how much of it
  is inside the solid, so cavities, walls and stray specks show without a section, red
  where the grid's edge is inside, a sign error from a mesh with holes.
- **Section** (✂): cuts the model with a plane to show inside it, such as a hollow's wall.
  The buttons set it square to X, Y or Z, flip which side is cut away and move it. In the
  3D view, drag its arrow to move it and its rings to tilt it. A rectangle on the plane
  marks the solid it cuts, and the key gives its size.
- **Ruler** (📏): click two points on the surface for the distance between them and its X,
  Y and Z parts. Hovering shows the coordinates of the point under the cursor; drag an end
  to move it. Hold Shift to keep the line along X, Y or Z.
- **Thickness** (|↔|): hover the surface to see the wall there and the gaps either side of
  it, along the surface's normal; click to keep it, read again as the model changes. On a
  section's cut face it measures across the wall the cut shows.
- **Camera** (🎥): front, side and top views, and framing the model.

The key below the 3D view shows the model's size and volume, the size of the solid the
section cuts, and the colours of the view mode and section when they are on.

### Exporting

Export mesh (Ctrl + E) writes the result as OBJ and STL. Export slices (Ctrl + Shift + E)
writes it as a stack of PNG images, one per layer of voxels, showing what is picked beside
the button: inside and outside, the signed or absolute distance, or one image of the
surface seen from above. Each export goes in a new numbered folder in `temp/`, in the
folder the app runs from, its files named after the object: `cow.obj`, `cow_occ_000.png`.

### Without a window

Given a command, distill runs an object's pipeline without opening a window and carries the
command out, for scripts and batch work: `export` writes the result, and `measure` prints
measurements of it as JSON. It needs a GPU, as the window does.

```sh
mise run run-release export assets/objects/cow.distill.ron out --slices occupancy
mise run run-release measure assets/objects/cow.distill.ron --volume --ray 0,10,0 0,-1,0
```

[docs/CLI.md](docs/CLI.md) describes every command and option, what each prints and its
exit codes.

## Controls

| Input | Action |
| --- | --- |
| Left-drag | Orbit around the model |
| Right-drag, middle-drag or Shift + left-drag | Pan |
| Wheel | Zoom towards the point under the cursor |
| Ctrl + O | Open an object |
| Ctrl + S | Save the object; Ctrl + Shift + S saves it under another name |
| Ctrl + Z | Undo a change to the steps; Ctrl + Shift + Z redoes it |
| Ctrl + E | Export the result as a mesh |
| Ctrl + Shift + E | Export the result as PNG slices |
| F | Frame everything shown |
| Numpad 1, 3, 7 | Front, side and top views |
| ? | Show or hide the list of controls |

Ctrl is ⌘ on a Mac. The mouse moves the camera only over the 3D view, and single keys (F,
the numpad, ?) work only there and while no text field has the keyboard; click outside the
panel to give them back. Ctrl + Z in the script editor undoes typing there instead.

## Development

| Task | What it does |
| --- | --- |
| `mise run run` | Run with developer overlays (FPS counter, wireframes) |
| `mise run run-remote` | Run with developer overlays and the control server |
| `mise run run-release` | Optimized build without developer overlays |
| `mise run profile` | Profile an optimized build with developer overlays in samply |
| `mise run fmt` | Format all code |
| `mise run lint` | Check formatting and run clippy with `-D warnings`, with and without developer overlays |
| `mise run test` | Run the tests that need no GPU |
| `mise run test-gpu` | Run the tests that need a GPU |
| `mise run ci` | Everything CI runs |

The tests that need a GPU are built only with the `gpu-tests` feature, and fail without
one. CI has no GPU, so run `mise run test-gpu` locally before opening a pull request that
touches GPU code.

Tests log nothing unless `DISTILL_TEST_LOG` asks, filtered as `RUST_LOG` would be (which
`mise.toml` sets for every command): `DISTILL_TEST_LOG=distill_bevy=debug mise run test-gpu`.
Add `-- --test-threads=1` to keep each test's logs together.

The window is drawn at the display's refresh while something changes, and about ten times a
second while nothing does, which the FPS overlay then shows. To see what a frame really
costs, run with `DISTILL_NO_VSYNC=1`, which draws as fast as it can all the time.

`mise run profile` records the app's CPU time with
[samply](https://github.com/mstange/samply) and opens it in the Firefox Profiler; arguments
go to the app, such as an object to open. On Linux, samply reads the kernel's performance
counters, which most distributions keep from users: allow them until the next reboot with
`sudo sysctl kernel.perf_event_paranoid=1`. The app must be launched under samply;
attaching to a running one fails.

| Cargo feature | Default | Effect |
| --- | --- | --- |
| `distill-dev` | Yes | FPS overlay, wireframes, and reloading files changed outside the app |
| `trace` | No | Bevy tracing spans for profiling, for example with Tracy |
| `remote` | No | The control server, below |
| `gpu-tests` | No | Builds the tests that need a GPU |

[docs/CLI.md](docs/CLI.md) describes the command line,
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) how distill is built and the rules it
follows, [docs/EXTENDING.md](docs/EXTENDING.md) how to add a command, a control-server
method, a library function or a modelling guide, [docs/GLOSSARY.md](docs/GLOSSARY.md)
the words it uses, and [docs/CHANGELOG.md](docs/CHANGELOG.md) how its architecture got
here.

## Driving distill from outside

### Control server

Built with the `remote` feature (`mise run run-remote`), the app answers Bevy's remote
protocol, JSON-RPC over HTTP on localhost:15702, so a script or a coding agent can drive
it. Anything on the machine can then change the app, so it is never on by default.
`scripts/brp` calls a method and prints its result (it needs `curl` and `jq`):

```sh
scripts/brp distill/status                                   # the object, its sizes, steps and errors
scripts/brp distill/command '{"command": "set_value", "step": 0, "name": "amount", "value": 0.1}'
scripts/brp distill/render '{"subject": "both"}'             # the models as a PNG in temp/
scripts/brp distill/view '{"section": {"enabled": true, "axis": "x", "position": 0.5}}'
scripts/brp distill/measure '{"volume": true, "rays": [{"origin": [0, 0, 5], "direction": [0, 0, -1]}]}'
```

`distill/command` does what the Pipeline window and file buttons do, with every path given
and nothing left to ask; steps are counted from 0. Every method's parameters and answers,
and every command, are defined with their JSON schemas in
[`crates/distill_protocol`](crates/distill_protocol/src), which the app and its clients
share. Bevy's own methods, such as `world.query`, work too.

### MCP server

`crates/distill_mcp` is an MCP server over stdio that gives an MCP client, such as Claude
Code, the control server as tools: one per method and per command, with renders and
screenshots sent as images. Its resources are the script library, with each function's
signature and how to call it, and guides to modelling with distill. It holds no state, and
needs the app running with the `remote` feature. `.mcp.json` registers it for Claude Code in
this folder; other clients run `cargo run --quiet --package distill_mcp` from it.

## License

MIT. See [LICENSE](LICENSE).
