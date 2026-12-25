# distill

distill is a 3D modelling tool where models are made with code: small shader scripts, run
live on the GPU, on the desktop and [in the browser](https://ramzia961.github.io/distill/).
Build a shape from nothing, or start from a mesh and hollow it, cut it, blend shapes into
it, or bend, twist and texture it. A model is a list of steps, each a script you can edit,
tune, reorder or switch off, and it follows as you do.

Underneath, the model is a signed distance field (SDF): for every point, how far it is from
the surface. The GPU makes one from the mesh and runs the steps over it in order. The result
can be cut open and measured, and exported as a mesh or as PNG slices.

It opens OBJ, STL and glTF meshes, and exports STL and OBJ. It also runs from the command
line, and coding agents can model with it through its MCP server.

**Status:** early development. Slices come out at the model's own resolution, not yet at a
resin printer's layers and pixels.

## Requirements

- [mise](https://mise.jdx.dev) for the pinned Rust toolchain and dev tasks. Without mise,
  use the Rust version named in `mise.toml` with rustup.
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
mise install                                           # Rust toolchain with clippy and rustfmt
mise run run -- open assets/objects/cow.distill.ron    # build and open the example object
```

The example is a cow with two steps, grow and ripple; press M over it to see the mesh it was
made from. Select a step on the left to edit its script below, which reruns a moment after
you stop typing, and press Ctrl + E to export the result as a mesh. Press ? for the list of
controls.

It also runs in a browser with WebGPU, such as a recent Chrome or Edge:
<https://ramzia961.github.io/distill/>. On Linux, Chrome and Brave need Vulkan turned on, at
`chrome://flags/#enable-vulkan` or `brave://flags/#enable-vulkan`. Models stay on your
computer. To serve it yourself, `mise run web`, then open <http://localhost:8080>.

A step's script is a function that returns the new distance to the surface at a point, given
the distance the steps before left there:

```wgsl
override amount: f32 = 0.05;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amount;  // grows the model by `amount`
}
```

## Documentation

| To | Read |
| --- | --- |
| Work with models, scripts and the tools in the window | [Using distill](docs/USING.md) |
| Export and measure from scripts, without a window | [Command line](docs/CLI.md) |
| Drive the app from a script or a coding agent | [Driving distill](docs/DRIVING.md) |
| Build, test and profile distill | [Developing](docs/DEVELOPING.md) |
| Learn how it is built, and the rules it keeps | [Architecture](docs/ARCHITECTURE.md) |
| Add a command, a method, a library function or a guide | [Extending](docs/EXTENDING.md) |
| Look up a type or function in the code | [Code reference](https://ramzia961.github.io/distill/docs/) |
| Look up a word | [Glossary](docs/GLOSSARY.md) |
| See how the architecture got here | [Change log](docs/CHANGELOG.md) |

## License

MIT. See [LICENSE](LICENSE).
