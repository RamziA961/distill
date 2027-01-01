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
computers and other users cannot. To run one window without it, set `DISTILL_NO_AGENTS=1`.
If you turn off agents in the settings, every window refuses their requests and cancels any
export they have running. The website and `--headless` jobs never have a control server.

`distill call` calls a method and prints its result. In a checkout, `scripts/call` builds
and runs it. If several windows are open, choose one with `--window`. The error without it
lists the numbers.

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
| `distill/start` | Calls one of the other methods when its turn comes, after everything that was started before. It answers at once with a number, such as `{"work": 0}`. |
| `distill/work` | Takes that number, and says what the work waits for, or what it answered. |
| `distill/cancel` | Cancels the work with that number, if it can still be stopped. |
| `distill/measure` | Measures the model: its overall shape, its volume, the box around it, where rays cross its surface, and the distance at given points. |
| `distill/render` | Writes a PNG of the result, the source mesh or both, using a separate camera. It can also show only the part in a given region. |
| `distill/screenshot` | Writes a PNG of the whole window. |
| `distill/view` | Sets how the preview draws the result, and the section through it. |
| `distill/camera` | Moves the window's camera. |
| `distill/action` | Performs an action, as its key or button would. |
| `distill/library` | Returns the library modules that scripts can import, with how to call each function, and the ready-made steps. |

- Commands take every path they need as a parameter, and never open a dialog. Relative paths
  start at the `folder` that comes with the request, which `distill call` sets to the one
  you run it in. Without a `folder`, they are refused.
- Steps are counted from 0.
- Parameters and functions that several steps share are in modules, which `add_module`,
  `set_module`, `rename_module` and `remove_module` change. To set a value of one, give
  `set_value` its `module` instead of a `step`.
- A command answers as soon as it is carried out, before the steps have run again. Before
  you look at the model or measure it, wait until the status reports `pipeline.settled`.
- An export goes on in the background, so that the window does not freeze. `distill call`
  waits for it and prints the files. A client that talks to the window itself should start
  the command with `distill/start`, and then ask `distill/work` until that answers with the
  files or the error. For a mesh, the answer also says how sound it is, with the
  [same fields](CLI.md#distill-mesh-check-file) as `distill mesh check`.
- What is started with `distill/start` is done in order. An export or a picture therefore
  has every change that was started before it, and none that was started after it. An export
  that cannot begin yet, because the steps or another export are still running, waits for up
  to two minutes before it fails. Meanwhile, later changes wait too, but not what only looks
  at the model. Called directly, such an export is refused with the error code 3.
- You can cancel work at any time before it begins. Once it has begun, only an export can be
  cancelled. This is mostly useful for meshes with sharp edges, which can take hours: they
  stop within moments and leave no file behind. Other exports only take seconds, so they
  usually finish anyway. To find out what happened, ask `distill/work`. It answers with the
  error code 4 if the work was cancelled, and with the usual result if it was finished.
- With `"steps": "before"`, `distill/start` waits for the steps to run before it calls the
  method, which is right for looking at the model. With `"steps": "after"`, the work is only
  done once they have run after it, which is right for changing the model. Both go on
  without the steps after 30 seconds.
- `save` and the exports do not replace a file that is already there, unless you pass
  `overwrite`. The exceptions are the open object's own file and your own earlier exports
  from the same window, as long as nothing else has changed them.
- PNGs are written to a new folder in `temp/`, where the app runs, unless you give a path.
  If the app cannot write there, the folder is in `distill/output/` in your cache folder,
  such as `~/.cache`. They appear a moment after the answer that names them.

The parameters and answers of every method, and every command, are described in the
[docs of `distill_protocol`](https://ramzia961.github.io/distill/docs/distill_protocol/index.html),
and how to connect in
[those of `distill_local`](https://ramzia961.github.io/distill/docs/distill_local/index.html).

## MCP server

`distill mcp` is an MCP server that runs over stdio. It gives an agent, in any MCP client,
tools that call the control server. There is one tool for each command, and one for each way
to look at the model, measure it or change how it is shown.

`.mcp.json` registers the server for agents that work in this folder. For other clients, the
robot in the app's top bar opens a page with the settings to copy, which run the program
with `mcp`:

```json
{ "mcpServers": { "distill": { "command": "/path/to/distill", "args": ["mcp"] } } }
```

The client starts the server, and distill does not have to be open:

- **If no window is open,** the tools that start an object (`new`, `open` and `import`) open
  one. It stays open when the agent leaves.
- **If one is open,** the tools use it, with the object that is open in it.
- **If several are open,** the agent chooses one with the `windows` tool, which lists them
  with their objects. It can also open another, up to the limit in the settings.

An agent keeps the window it has used, even if others open. If that window closes, the tools
say so and do not change to another. Relative paths start at the folder the server runs in.

The tools do the waiting for the agent. A command answers once the steps have run, and
reports its outcome and anything that went wrong. Exports, renders and measurements wait
until all earlier changes have finished. Renders and screenshots are returned as images.

While a tool waits, it says what for about once a second, in progress messages. Whether the
user or the agent sees them is up to the client.

If the client supports MCP's Tasks, a tool that has the window work for longer than five
seconds becomes a task. The client then checks on it, and the agent can go on with something
else. The window does what it was asked to in the order in which the calls reach it, whether
or not anyone checks. An agent that sends several calls at once cannot count on their order.

If the client cancels a task, or a call that is still waiting, the server cancels the work
in the window too. It does the same with any unfinished work when the client disconnects, so
an export that an agent has started does not go on after the agent is gone.

The server also offers these resources:

- the script library, at `distill://library/<module>`
- the ready-made steps, at `distill://library/steps`
- guides to modelling with distill, at `distill://skill/<name>`

The `guide` tool returns the same pages, for clients and sub-agents that cannot read
resources.
