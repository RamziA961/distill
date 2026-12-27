# Driving distill from outside

A script or a coding agent can control the running app. It can do what a person does in the
window, and see what they see. To work on an object without the app running, use the
[command line](CLI.md).

- [Control server](#control-server): JSON over a local socket, for scripts.
- [MCP server](#mcp-server): the same features as tools, for agents.

## Control server

Every open window of the app has a control server. It listens on a local socket of its own
(a named pipe on Windows), and answers one line of JSON with another. Any program that you
run on the same computer can connect to it and change the app, but web pages, other
computers and other users cannot. To run the app without it, set `DISTILL_NO_AGENTS=1`. The
website and `--headless` jobs never have one.

`scripts/call` calls a method and prints its result. If several windows are open, set
`DISTILL_WINDOW` to the number of one of them. The error without it lists the numbers.

```sh
scripts/call distill/status
scripts/call distill/command '{"command": "set_value", "values": [{"step": 0, "name": "amount", "value": 0.1}]}'
scripts/call distill/render '{"subject": "both"}'
scripts/call distill/render '{"region": {"min": [null, 0.5, null]}, "yaw": 0, "pitch": 0}'
scripts/call distill/view '{"section": {"enabled": true, "axis": "x", "position": 0.5}}'
scripts/call distill/measure '{"volume": true, "rays": [{"origin": [0, 0, 5], "direction": [0, 0, -1]}]}'
```

| Method | What it does |
| --- | --- |
| `distill/status` | Returns the object, its sizes, its steps and their errors, and whether its pipeline has settled. |
| `distill/command` | Changes the object: edits its steps, or starts, opens, imports, saves or exports an object. |
| `distill/measure` | Measures the model: its overall shape, its volume, the box around it, where rays cross its surface, and the distance at given points. |
| `distill/render` | Writes a PNG of the result, the source mesh or both, using a separate camera. It can also show only the part in a given region. |
| `distill/screenshot` | Writes a PNG of the whole window. |
| `distill/view` | Sets how the preview draws the result, and the section through it. |
| `distill/camera` | Moves the window's camera. |
| `distill/action` | Performs an action, as its key or button would. |
| `distill/library` | Returns the library modules that scripts can import, with how to call each function, and the ready-made steps. |

- Commands take every path they need as a parameter, and never open a dialog.
- Steps are counted from 0.
- A command answers as soon as it is carried out, before the steps have run again. Before
  you look at the model or measure it, wait until the status reports `pipeline.settled`.
- PNGs are written to a new folder in `temp/` unless you give a path. They appear a moment
  after the answer that names them.

The parameters and answers of every method, and every command, are defined in
`crates/distill_protocol/src/` with their JSON schemas. The sockets and the form of the
messages are in `connection.rs` there.

## MCP server

`crates/distill_mcp` is an MCP server that runs over stdio. It gives an MCP client, such as
Claude Code, tools that call the control server. There is one tool for each command, and one
for each way to look at the model, measure it or change how it is shown. A window of the app
has to be open. If there are several, `DISTILL_WINDOW` in the server's environment says
which one to use.

`.mcp.json` registers the server for Claude Code in this folder. For other clients, have
them run this command from the folder:

```sh
cargo run --quiet --package distill_mcp
```

The tools do the waiting for the agent. A command answers once the steps have run, and
reports its outcome and anything that went wrong. Exports, renders and measurements wait
until all earlier changes have finished. Renders and screenshots are returned as images.

The server also offers these resources:

- the script library, at `distill://library/<module>`
- the ready-made steps, at `distill://library/steps`
- guides to modelling with distill, at `distill://skill/<name>`

The `guide` tool returns the same pages, for clients and sub-agents that cannot read
resources.
