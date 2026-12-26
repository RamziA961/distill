# Driving distill from outside

A script or a coding agent can drive the running app, doing what a person does in its window
and seeing what they see. To work on an object without the app running, use the
[command line](CLI.md).

- [Control server](#control-server): JSON-RPC over HTTP, for scripts.
- [MCP server](#mcp-server): the same as tools, for agents.

## Control server

```sh
mise run run-remote -- open assets/objects/cow.distill
```

Built with the `remote` feature, the app answers Bevy's remote protocol, JSON-RPC over HTTP,
on localhost:15702. Anything on the machine can then change the app, so it is never on by
default.

`scripts/brp` calls a method and prints its result. It needs `curl` and `jq`:

```sh
scripts/brp distill/status
scripts/brp distill/command '{"command": "set_value", "step": 0, "name": "amount", "value": 0.1}'
scripts/brp distill/render '{"subject": "both"}'
scripts/brp distill/render '{"region": {"min": [null, 0.5, null]}, "yaw": 0, "pitch": 0}'
scripts/brp distill/view '{"section": {"enabled": true, "axis": "x", "position": 0.5}}'
scripts/brp distill/measure '{"volume": true, "rays": [{"origin": [0, 0, 5], "direction": [0, 0, -1]}]}'
```

| Method | What it does |
| --- | --- |
| `distill/status` | The object, its sizes, its steps and their errors, and whether its pipeline has settled. |
| `distill/command` | Changes the object: edits its steps, starts, opens, imports, saves, exports. |
| `distill/measure` | Measures the model: its shape as a whole, its volume, the box around it, where rays cross its surface, the distance at points. |
| `distill/render` | Writes a PNG of the result, the source mesh or both, or of the part in a region, from a camera of its own. |
| `distill/screenshot` | Writes a PNG of the whole window. |
| `distill/view` | Sets how the preview draws the result, and the section through it. |
| `distill/camera` | Moves the window's camera. |
| `distill/action` | Takes an action as its key or button would. |
| `distill/library` | The library modules scripts import, with how to call each function, and the ready-made steps. |

- Commands take every path they need and never open a dialog.
- Steps are counted from 0.
- A command answers once it is carried out, before the steps have run again. Wait for
  `pipeline.settled` in the status before looking or measuring.
- PNGs go in a new folder in `temp/` unless given a path, and appear a moment after the
  answer that names them.

Every method's parameters and answers, and every command, are defined with their JSON
schemas in `crates/distill_protocol/src/`. Bevy's own methods, such as `world.query`, work
too.

## MCP server

`crates/distill_mcp` is an MCP server over stdio that gives an MCP client, such as Claude
Code, tools that call the control server: one for each command, and one for each way to look
at the model, measure it or set how it is shown. It needs the app running with the `remote`
feature.

`.mcp.json` registers it for Claude Code in this folder. Other clients run this from it:

```sh
cargo run --quiet --package distill_mcp
```

Its tools save an agent the waiting: a command answers once the steps have run, with its
outcome and anything that went wrong, and exports, renders and measurements wait for every
change before them. Renders and screenshots come back as images.

Its resources are the script library, at `distill://library/<module>`, the ready-made steps,
at `distill://library/steps`, and guides to modelling with distill, at
`distill://skill/<name>`. The `guide` tool reads the same pages, for clients and sub-agents
that cannot read a resource.
