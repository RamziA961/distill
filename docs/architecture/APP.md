# The app and its clients

This page explains how the open object is changed, saved and exported, and who can ask for
it. It is part of the [architecture](../ARCHITECTURE.md).

```mermaid
flowchart LR
    editor["Editor and keys"] --> run["command::run"]
    cli["Command line"] --> run
    client["Agent<br/>in an MCP client"] -->|"stdio"| mcp["distill_mcp"]
    mcp -->|"local socket"| server["Control server"]
    server --> run
    run --> object["Open object<br/>model and pipeline"]
    run --> output["Exports"]
    object <--> file["*.distill<br/>or an OBJ, STL or glTF to import"]
```

- [The open object](#the-open-object)
- [Recovery](#recovery)
- [Commands and history](#commands-and-history)
- [The editor](#the-editor)
- [Exports and measuring](#exports-and-measuring)
- [Command line](#command-line)
- [Control server](#control-server)
- [MCP server](#mcp-server)
- [Where to start in the code](#where-to-start-in-the-code)

## The open object

The app works on one object at a time, which is the `OpenObject` resource. Opening or
importing an object replaces the old model with a new one.

An object file (`.distill`) is a zip, so it opens on any computer and other programs can
unpack it. It contains:

- `object.ron`: the number of its [format](FILE_FORMATS.md) and the pipeline's steps, with
  their full scripts. You can read the scripts line by line.
- `mesh.glb`: the source mesh, unless the object has none. It contains only positions and
  triangles, whatever format it was imported from. This takes far less space than text, and
  could also hold colours and textures in the future.

## Recovery

While the open object has unsaved changes, the app keeps a recovery copy of it. The copy is
updated about every two seconds if anything has changed, and is deleted once the changes are
saved or discarded.

**A running app holds a lock on its copy.** The system releases it however the app ends. A
copy that nothing holds must therefore have been left behind by a crash, and the app offers
it in the Restore menu.

**Recovery and objects know nothing about each other.** They meet only in `Drafts`, which
gives the open object's unsaved changes and takes requests to restore some.

**The rules are the same on every platform.** `Store` has them, and only `Place` knows where
the copies are: in the user's data folder, or in a browser in the site's IndexedDB.

## Commands and history

Everything done to the object is a `Command`, expressed as data: opening, importing, saving,
exporting, and every edit to the pipeline. All of them are carried out in one place,
`command::run`. A command contains everything it needs, so it never opens a dialog or asks a
question.

The history is made by comparing the steps before and after each command, and at the end of
each frame, to catch edits that were made in other ways. Every kind of change is therefore
recorded in the same way, along with whether the user or an agent made it.

## The editor

The panels are drawn with `bevy_egui`, which only the app uses. Buttons and keys send
commands. File dialogs and the question about unsaved changes come before the command is
sent. The question comes last, after a file has been picked, so that the answer applies to
the object as it is at that moment.

Three rules keep the window easy to learn:

- **Each control has one place**, which depends on what it affects. Controls for the whole
  object and for the app itself are in the top bar, and controls for the steps are in the
  pipeline panel. The toolbar of the 3D view controls what the view shows.
- **Nothing can be done only from the keyboard.** The keymap is a single table of actions
  and their keys, and buttons send the same actions.
- **Only one thing asks at a time.** Everything that opens over the window goes through
  `dialog::modal`. The app's own shortcuts do not work until it is closed.

## Exports and measuring

- **Meshes** are made from the result and written as STL, OBJ or glTF. `src/output/units.rs`
  decides which unit each format is in, and what the user is told.
- **Slices** are PNGs, one for each layer of the grid, in one zip. The command line and the
  control server can also write them as separate files, so that an agent can look at them.
- **Measuring** works on a copy of the field, not on a mesh. It can also describe the
  overall shape, which tells an agent much of what a picture would.

## Command line

A job, such as exporting or measuring, runs in the same way with or without a window. It
uses the same commands and measuring code as the window and the control server. Only jobs
can be `--headless`, because the app would have nothing to do without one.
[CLI.md](../CLI.md) describes each command.

## Control server

Every window has a control server, so that an agent can join in what a person has open.
[DRIVING.md](../DRIVING.md) lists its methods. These decisions keep it safe:

- **It listens on a local socket and not on a network port**, because any web page that is
  open on the computer could reach a port. The sockets are in a folder that only the user
  can open, which is also how clients find the windows.
- **Only distill's own methods can be called.** Bevy's remote protocol runs them, and its
  own could change anything in the app.
- **The user can turn off agents.** A window then still answers, but only to say so. If it
  could not be found instead, an agent would take it for closed and try to open another.
- **An agent does not replace files that it did not write**, unless its command says to
  `overwrite`. It can save the open object to the object's own file, and export again to
  files that agents exported from the same window, but only while nobody else has changed
  them. The user can replace any file, as the file dialogs ask first. Every save and export
  goes through `Writer`, which decides this.
- **Relative paths start at the client's folder**, which each request names. A client can
  run in another folder than the window, so the same path could otherwise mean two different
  files.

A render uses a separate camera and shows only its subject, so the editor and the window's
view do not appear in the picture. To show only a part, it narrows the lens instead of
moving closer, because a camera close to one part could end up inside another.

## MCP server

The MCP server is in the same program as the app, and runs in a process of its own for each
agent. It remembers which window its agent uses, and opens one if there is none. The window
outlives the server.

- **It has no logic of its own.** Each tool is a call to the control server, and its schema
  comes from `distill_protocol`, so the tools always match what the app accepts.
- **It waits for the steps to run.** A command is answered once the pipeline has settled,
  and exports, renders and measurements are delayed until then.
- **It says little.** The answer to a command contains what it did and what went wrong, but
  not the full status. The status grows with every step, and an agent would pay to read it
  again after every change.
- **Guides are read when needed.** Agents read one guide before any modelling, which lists
  the others and when to read each. A tool returns the same pages as the server's resources,
  because some clients cannot read resources.
- **What only works on the agent's own computer is kept apart**, in the module `local`. A
  server that runs elsewhere would need the same tools, but another way to reach the app.

## Where to start in the code

Each file starts with a comment that explains it, and the
[Rust docs](https://ramzia961.github.io/distill/docs/distill/index.html) begin with what
happens when something is changed.

| To change | Start at |
| --- | --- |
| What can be done to an object | `src/command.rs`, with the commands in `crates/distill_protocol/src/command.rs` |
| The open object, its file and its history | `src/object.rs` |
| The panels and the toolbar | `src/ui/editor.rs` |
| The look of the window | `src/ui/theme.rs` |
| Keys | `src/ui/keymap.rs` |
| Settings | `src/ui/settings.rs`, `crates/distill_local/src/settings.rs` |
| Exports | `src/output.rs` |
| Recovery | `src/recovery.rs` |
| The command line | `src/cli/launch.rs` |
| What agents can do | `src/remote.rs` for the control server, `crates/distill_mcp/src/tools.rs` for the tools |
