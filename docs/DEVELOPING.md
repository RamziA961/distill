# Developing distill

This page explains how to build, check and profile distill.
[ARCHITECTURE.md](ARCHITECTURE.md) describes how it is built, and
[EXTENDING.md](EXTENDING.md) explains how to add to it.

## Tasks

| Task | What it does |
| --- | --- |
| `mise run run` | Runs the app with wireframes and hot reload |
| `mise run run-release` | Runs an optimized build without developer overlays |
| `mise run profile` | Profiles an optimized build with developer overlays in samply |
| `mise run web` | Serves the app as a web page on this computer and rebuilds it when files change |
| `mise run web-build` | Builds the web page into `target/web`, optimized for a small download |
| `mise run docs` | Builds the code's documentation into `target/web/docs`. Run it after `web-build`, which empties `target/web` |
| `mise run fmt` | Formats all code, Markdown, JSON and shell scripts |
| `mise run lint` | Checks formatting and the links in the Rust docs, and runs clippy with `-D warnings`, with and without developer overlays and for the browser |
| `mise run test` | Runs the tests that do not need a GPU. Name modules to run only their tests, as in `mise run test recovery` |
| `mise run update-formats` | Describes the formats of saved files again and saves samples in them, after a change to one that is not released. See [File formats](architecture/FILE_FORMATS.md#what-catches-a-mistake) |
| `mise run test-gpu` | Runs the tests that need a GPU, one at a time. Name areas to run only their tests, as in `mise run test-gpu budget`. `--quick` leaves out the slow ones. `--list` shows the areas. `--parallel` runs several at once, which is faster but can make the desktop stutter |
| `mise run ci` | Runs everything that CI runs |

## Finding your way in the code

The [Rust docs](https://ramzia961.github.io/distill/docs/) are the way into the code. Each
crate's front page says what it is for and explains the words that it uses.
`cargo doc --workspace --no-deps --open` builds them for the code that you have. A good
order is:

1. [`distill`](https://ramzia961.github.io/distill/docs/distill/index.html), the app: what
   happens when something is changed, from the button to the picture.
2. [`distill_core`](https://ramzia961.github.io/distill/docs/distill_core/index.html): what
   a field is, with a small example that goes from a mesh to a field and back.
3. [`distill_bevy`](https://ramzia961.github.io/distill/docs/distill_bevy/index.html): how a
   model is kept up to date and drawn.
4. [`distill_script`](https://ramzia961.github.io/distill/docs/distill_script/index.html):
   what a script is, and how it is checked and changed.
5. [`distill_gpu`](https://ramzia961.github.io/distill/docs/distill_gpu/index.html): how the
   GPU does the work.
6. [`distill_solid`](https://ramzia961.github.io/distill/docs/distill_solid/index.html): how
   a model becomes a solid with flat and round faces, and a STEP file. Nothing else needs it
   yet.

Every shader has a page too: those of the
[library](https://ramzia961.github.io/distill/docs/distill_script/shaders/index.html) and
those of the
[GPU passes](https://ramzia961.github.io/distill/docs/distill_gpu/shaders/index.html).

Read [Architecture](ARCHITECTURE.md) for the rules that the code follows and the reasons for
them. To add something, start with [Extending](EXTENDING.md) instead.

## Tests

Each crate's tests are next to its code or in its `tests/` folder. Tests that need a GPU
have their own test targets: `gpu` in `distill_gpu`, and `headless` in `distill_bevy` and
the app. They are built only with the `gpu-tests` feature, and they fail on a machine
without a GPU.

The tests in `tests/code` read our own code as text, and check rules that the compiler does
not know: which parts may use which others, that everything public has a single path, that
each file says what it is for, and that public types and functions have a comment.
`tests/docs.rs` checks the paths and links in the docs.

Keep the short scripts that a test runs in the test, next to the numbers that they have to
match. Put one that is longer than about ten lines in a `.wesl` file beside the test, and
load it with `include_str!`.

While you work, run only the tests for the areas you changed, such as
`mise run test-gpu budget true_distances`. An area is the name of a test file, or of a
folder of them: `drawing`, `field` and `grid` each hold several. A test that is also about
another area has a tag for it, so it runs with both:

```rust
#[tag(true_distances)]
#[test]
fn a_wall_is_the_thickness_asked_for_after_measuring_distances_again() {
```

The tests in `src/ui_tests/gpu.rs` are about many areas, so each of them needs a tag.

The `slow` tag is for tests that take more than about three minutes in CI, on its software
GPU driver. CI has no real GPU, so it runs the GPU tests in three ways:

- **On every pull request,** the tests of `distill_gpu` that are not slow.
- **Every night,** if `main` has changed, all tests that are not slow.
- **On demand,** the "Nightly" workflow on any branch, for all areas or only some, with or
  without the slow tests.

Run all of them with `mise run test-gpu` before you open a pull request that touches GPU
code, because the slow ones never run by themselves. CI also always skips the tests tagged
`real_gpu`, which do not pass on the software driver.

Tests do not log anything unless you set `DISTILL_TEST_LOG`, which takes the same filters as
`RUST_LOG`: `DISTILL_TEST_LOG=distill_bevy=debug mise run test-gpu`. It is a separate
variable because `mise.toml` sets `RUST_LOG` for every command. If you run the tests with
`cargo test`, add `-- --test-threads=1` to keep each test's logs together.

The app's `ui_tests` press the editor's buttons and keys and check the text it shows. They
answer the file dialogs themselves. They need neither a window nor a GPU, so CI runs them,
but they cannot check colours or layout. They do not run any steps either, except in
`ui_tests::gpu`, which needs a GPU.

The app's `headless` tests run its commands as separate processes with `--headless`, as a
script would. They include a benchmark that checks the objects in `assets/benchmark/`
against the requirements of each modelling task. The modelling evals for agents are in
`crates/distill_mcp/skill/evals/`.

## Profiling

While something is changing, the window is drawn at the display's refresh rate, and the top
bar shows the frame rate. When nothing is changing, it is drawn about ten times a second. To
see what a frame really costs, set `DISTILL_NO_VSYNC=1`, which makes the app draw as fast as
it can all the time.

`mise run profile` records the app's CPU time with
[samply](https://github.com/mstange/samply) and opens the recording in the Firefox Profiler.
Any arguments are passed to the app, such as `open` and an object. On Linux, samply reads
the kernel's performance counters, which most distributions do not let users access. To
allow it until the next reboot, run `sudo sysctl kernel.perf_event_paranoid=1`. Samply has
to launch the app itself, because attaching to a running app fails.

### When the GPU is slow

samply only sees the CPU. To see how long the work on the GPU takes, log each stage, and
compare the times at the start of the lines:

```sh
RUST_LOG=distill_bevy=debug,distill_bevy::gpu::slabs=info \
  cargo run --release -- measure --headless --volume assets/objects/cow.distill
```

This shows the rough look, the voxelizing and the runs of the steps, and whether any of them
happened more than once. A step that runs again needed more bricks or read further than was
measured. Without `distill_bevy::gpu::slabs=info`, it also shows every part that the work
was split into.

If the model is slow to draw and not to compute, choose the view **Step count** in the
toolbar. It shows where rays need many samples. The cause is often a step that makes the
field steep, which the status reports as `steepness`.

## In a browser

The app can also be built for `wasm32-unknown-unknown`, to run in a browser with WebGPU.
[Trunk](https://trunkrs.dev) builds the page from `web/index.html`. The script
`web/start.mjs` shows the loading progress on the page, and any error that occurs. The page
stays covered until the app says that its first complete picture is drawn. If the browser or
its GPU cannot run the app, it says why and what to do.

Safari stops drawing while it compiles shaders, even in the background. In Safari, the page
therefore compiles each one in a worker first, after which Safari has it ready. The script
`web/compile_apart.mjs` does this, so the app itself does not have to know.

`mise run test-web` tests these scripts, and needs Node.js.

`mise run web-build` creates a folder of files that any web server can serve from any path.
The files are small to download but slow to build, and the server should compress them.

### On a phone, a tablet or another computer

Browsers only let a page use the GPU if it comes from this computer or over https. To open
the page on another device, make a certificate for this computer's address in your network,
which is `192.168.1.20` here, and serve the page with it:

```sh
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=distill" \
  -addext "subjectAltName=IP:192.168.1.20" \
  -keyout target/key.pem -out target/cert.pem
mise run web -- --release --address 0.0.0.0 \
  --tls-key-path "$PWD/target/key.pem" --tls-cert-path "$PWD/target/cert.pem"
```

Then open <https://192.168.1.20:8080> on the device, and accept the warning about the
certificate. If the page cannot be reached, a firewall may be blocking the port. Anyone in
the network can open the page while this runs, so stop it when you are done. Safari may keep
showing an old version of the page: add something new to the address, such as `?2`.

Code that differs in the browser is behind `cfg(target_family = "wasm")`. A web page cannot
wait for the GPU, start threads or read the clock with `std::time::Instant`, so use Bevy's
`Instant` instead.

## The website

`.github/workflows/deploy.yml` publishes the app and its code's documentation on GitHub
Pages. The page that `mise run web-build` creates is served at
<https://ramzia961.github.io/distill/>, and the documentation from `mise run docs` is served
under `docs/`. The workflow runs when CI passes on `main`, and can also be started by hand.
GitHub lists each time the website was published under the environment `distill-web`.

## Cargo features

| Cargo feature | Default | Effect |
| --- | --- | --- |
| `distill-dev` | Yes | Shows a wireframe of the grid's box, reloads files that change outside the app, shows [the mesh that an export writes](architecture/PREVIEW.md#modes) and what is wrong with it, and offers [meshes with sharp edges](architecture/EXACT_MESHES.md) in the Export panel, with `distill export --sharp-edges` and to agents |
| `trace` | No | Adds Bevy's tracing spans for profiling, for example with Tracy |
| `gpu-tests` | No | Builds the tests that need a GPU |
| `local`, of `distill_mcp` | Yes | Keeps the MCP server's tasks in its own memory, which only suits a server on the user's computer. Without it, the server offers no tasks |
