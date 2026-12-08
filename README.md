# distill

distill turns triangle meshes into signed distance fields (SDFs) on the GPU, with the goal of
modifying them with user-written shader scripts and turning the result back into a mesh.

**Status:** early development. Today it loads an OBJ mesh, voxelizes it into a 128³ SDF with a
compute shader, renders the SDF by raymarching inside Bevy, and exports it as an OBJ or STL
mesh. A user script runs on the SDF before it is drawn and exported. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the current and target
architecture.

## Requirements

- [mise](https://mise.jdx.dev) for the pinned Rust toolchain and dev tasks. Without mise, use
  the Rust version named in `mise.toml` with rustup.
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

The app loads `assets/models/cow.obj` at startup and runs the pipeline
`assets/pipelines/grow_and_ripple.pipeline.ron` on its SDF. A pipeline is a list of steps,
each a script with its values, run in order: each step reads what the one before wrote. A
script is a WESL function `fn sdf(p: vec3<f32>, d: f32) -> f32` that returns the new
distance at `p` given the old one, `d`; its `override` declarations are its parameters, and
each step sets its own values for them. Changing a step reruns the pipeline from that step.

The editor panel lists the pipeline's steps. Selecting one opens its script, to swap for
another from `assets/scripts`, edit, or set the step's values. Values the step sets are in
bold and win over the script's defaults; ↺ returns one to its default. Adding, removing and
reordering steps, and saving the pipeline, are still to come; values set in the panel last
until the app closes.

Script edits run a moment after you stop typing; the script's file changes only when you
save (Ctrl + S or Save). If a script does not compile, its error is shown with its line
marked, and the last version that did keeps running. Files saved from another editor are
picked up too. The buttons at the end of the script's row dock the panel on the left or
right, beside the 3D view, or float it as a window to drag anywhere over the scene. Script files end in `.distill.wesl`, as Bevy loads plain `.wesl` files as shaders.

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

## Controls

| Input | Action |
| --- | --- |
| Mouse | Look around (while the cursor is captured) |
| W A S D | Move |
| Shift + L | Capture the cursor to fly, or release it to use the panel |
| Ctrl + S | Save the script, while the panel has the keyboard |
| C | Save the SDF as PNG slices in `temp/` |
| Shift + C | Cycle the snapshot type: occupancy, signed distance, absolute distance, max surface projection |
| E | Mesh the SDF and save it as OBJ and STL in `temp/` |

While a field in the panel has the keyboard, keys go to it, not to the app; click outside
the panel to give them back.

## Cargo features

| Feature | Default | Effect |
| --- | --- | --- |
| `distill-dev` | Yes | FPS overlay, wireframes, axis gizmos, and reloading files changed outside the app |
| `trace` | No | Bevy tracing spans for profiling, for example with Tracy |

## License

MIT. See [LICENSE](LICENSE).
