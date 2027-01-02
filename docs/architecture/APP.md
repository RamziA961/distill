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

## The open object

The app works on one object at a time, which is the `OpenObject` resource. Opening or
importing an object replaces the old model with a new one.

An object file (`.distill`) is a zip, so it opens on any computer and other programs can
unpack it. It contains:

- `object.ron`: the number of its [format](FILE_FORMATS.md), the pipeline's steps with their
  full scripts, and the modules that the scripts share. You can read them line by line.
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

The panels are drawn with `bevy_egui`, which only the app uses. They are put together from
the parts in `src/ui/theme`. A control there is an egui widget, which is first described and
then added, as in `ui.add(Button::primary("Export").full_width())`, so that controls can be
combined. Buttons and keys send commands. File dialogs and the question about unsaved
changes come before the command is sent. The question comes last, after a file has been
picked, so that the answer applies to the object as it is at that moment.

Three rules keep the window easy to learn:

- **Each control has one place**, which depends on what it affects. Controls for the whole
  object and for the app itself are in the top bar, and controls for the steps are in the
  pipeline panel. The toolbar of the 3D view controls what the view shows.
- **Nothing can be done only from the keyboard.** The keymap is a single table of actions
  and their keys, and buttons send the same actions.
- **Only one thing asks at a time.** Everything that opens over the window goes through
  `dialog::modal`. The app's own shortcuts do not work until it is closed.

## Exports and measuring

- **Meshes** are made from the result and written as STL, OBJ or glTF. Each format has a
  rule for which unit its numbers are in, and the user is told. Every mesh is checked for
  holes and other problems, because a file can be written without fault and still be of no
  use to a slicer. Agents get the counts, and the log has a warning if it is not a clean
  solid.
- **Slices** are PNGs, one for each layer of the grid, in one zip. The command line and the
  control server can also write them as separate files, so that an agent can look at them.
- **Exports from the Export panel and from agents go on in the background.** The window
  keeps drawing, because the files are made on another thread. In a browser, which has only
  one, the work pauses often enough for the page to draw. Only the command line waits for
  exports. Files that are being written are finished before distill closes, but a mesh with
  sharp edges that is still being made is not, because it can take very long.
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

Slow work is started, and asked about later. The window numbers it, does it in the order in
which it was started, and keeps the results for a while. It is the window that keeps the
order, because only it knows when the steps have run. A client that held back an export
until then could send it too late, after a change that came later.

A render uses a separate camera and shows only its subject, so the editor and the window's
view do not appear in the picture. To show only a part, it narrows the lens instead of
moving closer, because a camera close to one part could end up inside another.

## MCP server

The MCP server is in the same program as the app, and runs in a process of its own for each
agent. It remembers which window its agent uses, and opens one if there is none. The window
outlives the server.

- **It has no logic of its own.** Each tool is a call to the control server, and its schema
  comes from `distill_protocol`, so the tools always match what the app accepts.
- **It hands all work to the window at once**, and then asks again and again whether it is
  done. A command is answered once the steps have run, and exports, renders and measurements
  are delayed until then.
- **It cancels work that nobody is waiting for.** This happens when the agent's program
  cancels a call or a task, and also when the program closes. Otherwise, a long export could
  keep the GPU busy for hours after the agent is gone. The server has to do this, because
  the window cannot tell that an agent has left: every request comes over a new connection.
  In two rare cases, the work goes on regardless: when the server is killed, and when the
  window was too busy to confirm that it had started the work.
- **A tool that takes longer than a few seconds becomes a task**, if the agent's program
  supports MCP's Tasks. The program gets an id, asks now and then how the task is doing, and
  can cancel it, while the agent does something else. For other programs, the call waits
  until the tool is done.
- **A task is data, not something that runs.** It only says which work to ask which window
  about. Where tasks are kept can therefore be changed without changing the tools. So far
  they are only kept in the server's own memory, which is enough on the user's computer. A
  server that runs elsewhere needs another store, so this one is behind the
  [feature `local`](../DEVELOPING.md#cargo-features) of `distill_mcp`. A server without a
  store offers no tasks.
- **It says little.** The answer to a command contains what it did and what went wrong, but
  not the full status. The status grows with every step, and an agent would pay to read it
  again after every change.
- **Guides are read when needed.** Agents read one guide before any modelling, which lists
  the others and when to read each. A tool returns the same pages as the server's resources,
  because some clients cannot read resources.
- **What only works on the agent's own computer is kept apart**, in the module `local`. A
  server that runs elsewhere would need the same tools, but another way to reach the app.
  That includes tasks, which name a window on this computer. The module is not behind the
  feature `local` yet, as there is no other way to reach the app so far.
