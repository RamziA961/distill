# distill

distill is a 3D modelling tool in which you make models with code. You write small shader
scripts and they run live on the GPU, on the desktop or
[in the browser](https://ramzia961.github.io/distill/). You can build a shape from nothing,
or start from a mesh and hollow it, cut it, blend shapes into it, or bend, twist and texture
it. A model is a list of steps. Each step is a script that you can edit, tune, reorder or
switch off, and the model updates as you work.

Internally, the model is a signed distance field (SDF), which stores how far each point is
from the surface. The GPU creates the field from the mesh and runs the steps over it in
order. You can cut the result open, measure it, and export it as a mesh or as PNG slices.

distill opens OBJ, STL and glTF meshes, and exports STL, OBJ and glTF, for any 3D printer's
slicer, for games or for other 3D software. It also runs from the command line, and coding
agents can use it to model through its MCP server.

**Status:** early development. Slices are exported at the model's own resolution. They do
not yet match the layers and pixels of a printer that builds from images.

## Requirements

- [mise](https://mise.jdx.dev), which installs the pinned Rust toolchain and runs the
  development tasks. Without mise, use rustup to install the Rust version named in
  `mise.toml`.
- [Git LFS](https://git-lfs.com), which stores the example meshes and objects. Install it
  and run `git lfs install` once before you clone. If you have already cloned the repository
  without it, run `git lfs pull` in the clone.
- A GPU that supports Vulkan, Metal or DirectX 12.
- On Linux, Bevy's system libraries. On Debian or Ubuntu:

  ```sh
  sudo apt-get install libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev pkg-config
  ```

  Other distributions are listed in
  [Bevy's Linux dependencies](https://github.com/bevyengine/bevy/blob/main/docs/linux_dependencies.md).

## Getting started

```sh
mise install                                           # Rust toolchain with clippy and rustfmt
mise run run -- open assets/objects/cow.distill    # build and open the example object
```

The example is a cow with two steps, grow and ripple. To see the mesh it was made from,
press M with the cursor over the model. Select a step on the left to edit its script in the
panel below. The script reruns a moment after you stop typing. Press Ctrl + E to export the
result as a mesh, and ? to list the controls.

distill also runs in browsers that support WebGPU, such as recent versions of Chrome and
Edge: <https://ramzia961.github.io/distill/>. If yours cannot run it, the page says why. On
Linux, you need to turn on Vulkan in Chrome or Brave, at `chrome://flags/#enable-vulkan` or
`brave://flags/#enable-vulkan`. Your models stay on your computer. To serve the page
yourself, run `mise run web` and open <http://localhost:8080>.

A step's script is a function that runs at each point. It receives the distance to the
surface that the previous steps produced, and returns the new distance:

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
| Control the running app from a script or a coding agent | [Driving distill](docs/DRIVING.md) |
| Build, test and profile distill | [Developing](docs/DEVELOPING.md) |
| Learn how distill is built and which rules the code follows | [Architecture](docs/ARCHITECTURE.md) |
| Add a command, a method, a library function or a guide | [Extending](docs/EXTENDING.md) |
| Look up a type or function in the code | [Code reference](https://ramzia961.github.io/distill/docs/) |
| Look up a term | [Glossary](docs/GLOSSARY.md) |
| See how the architecture has changed | [Change log](docs/CHANGELOG.md) |

## License

MIT. See [LICENSE](LICENSE).
