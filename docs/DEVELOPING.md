# Developing distill

How to build, check and profile distill. [ARCHITECTURE.md](ARCHITECTURE.md) says how it is
built, and [EXTENDING.md](EXTENDING.md) how to add to it.

## Tasks

| Task | What it does |
| --- | --- |
| `mise run run` | Run with wireframes and hot reload |
| `mise run run-remote` | Run with developer overlays and the control server |
| `mise run run-release` | Optimized build without developer overlays |
| `mise run profile` | Profile an optimized build with developer overlays in samply |
| `mise run web` | Serve the app as a web page on this computer, built again on changes |
| `mise run web-build` | Build the web page into `target/web`, small to download |
| `mise run docs` | Build the code's documentation, and put it in `target/web/docs`, after `web-build`, which empties `target/web` |
| `mise run fmt` | Format all code and Markdown |
| `mise run lint` | Check formatting and run clippy with `-D warnings`, with and without developer overlays, and for the browser |
| `mise run test` | Run the tests that need no GPU |
| `mise run test-gpu` | Run the tests that need a GPU |
| `mise run ci` | Everything CI runs |

## Tests

Each crate's tests are beside its code or in its `tests/` folder. Those that need a GPU are
test targets of their own, `gpu` in `distill_gpu` and `headless` in `distill_bevy` and the
app. They are built only with the `gpu-tests` feature, and fail without a GPU. CI has none,
so run `mise run test-gpu` before opening a pull request that touches GPU code.

While working, run only the tests of what changed, by the name of their file:
`cargo test -p distill_bevy --all-features --test headless budget::`.

Tests log nothing unless `DISTILL_TEST_LOG` asks, filtered as `RUST_LOG` would be (which
`mise.toml` sets for every command):
`DISTILL_TEST_LOG=distill_bevy=debug mise run test-gpu`. Add `-- --test-threads=1` to keep
each test's logs together.

The app's `ui_tests` press the editor's buttons and keys and read what it says, with neither
a window nor a GPU, so CI runs them. They answer the file dialogs themselves. They see no
colours or layout, and no steps run, but in `ui_tests::gpu`, which needs a GPU.

The app's `headless` tests run its commands as separate processes with `--headless`, as a
script would. Their benchmark checks the objects in `assets/benchmark/` against what each
modelling task asks for. The modelling evals, for agents, are in
`crates/distill_mcp/skill/evals/`.

## Profiling

The window is drawn at the display's refresh while something changes, and about ten times a
second while nothing does; the top bar gives the rate while something changes. To see what a
frame really costs, run with `DISTILL_NO_VSYNC=1`, which draws as fast as it can all the
time.

`mise run profile` records the app's CPU time with
[samply](https://github.com/mstange/samply) and opens it in the Firefox Profiler; arguments
go to the app, such as `open` and an object. On Linux, samply reads the kernel's performance
counters, which most distributions keep from users: allow them until the next reboot with
`sudo sysctl kernel.perf_event_paranoid=1`. The app must be launched under samply; attaching
to a running one fails.

## In a browser

The app also builds for `wasm32-unknown-unknown` and runs in a browser with WebGPU.
[Trunk](https://trunkrs.dev) builds the page for it from `web/index.html`, which shows
loading and what went wrong, by `web/start.mjs`. `mise run web-build` makes a folder of
files for any web server, in any folder of it, small to download but slow to build; the
server should compress them. What differs in the app is behind
`cfg(target_family = "wasm")`. A page cannot wait for the GPU, start threads or read the
clock with `std::time::Instant`, so take Bevy's.

## The website

`.github/workflows/deploy.yml` puts the app and its code's documentation on GitHub Pages:
the page `mise run web-build` makes at <https://ramzia961.github.io/distill/>, and what
`mise run docs` does in `docs/` beside it. It runs once CI passes on `main`, or by hand.

## Cargo features

| Cargo feature | Default | Effect |
| --- | --- | --- |
| `distill-dev` | Yes | Wireframes, of the grid's box and the source mesh, and reloading files changed outside the app |
| `trace` | No | Bevy tracing spans for profiling, for example with Tracy |
| `remote` | No | The [control server](DRIVING.md#control-server) |
| `gpu-tests` | No | Builds the tests that need a GPU |
