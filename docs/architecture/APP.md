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
- [Code](#code)

## The open object

The app works on one object at a time. The `OpenObject` resource holds the model's entity,
its pipeline and the source mesh. Opening or importing an object replaces the old model with
a new one. The new model is scaled on screen so that its longest side is 2 units, but its
own units do not change.

An object file (`.distill`) is a zip, so it opens on any computer and other programs can
unpack it. It contains:

- `object.ron`: the number of its [format](FILE_FORMATS.md) and the pipeline's steps, with
  their full scripts. Strings are written unescaped, so you can read the scripts line by
  line.
- `mesh.glb`: the source mesh, unless the object has none. It contains only positions and
  triangles, whatever format it was imported from. Corners in the same place are joined, and
  all the meshes in a glTF scene become one. Because the file is glTF, it could also hold
  colours and textures in the future.

A mesh takes far less space in this form than as text. It has its own entry in the zip
because the steps change far more often than the mesh does.

## Recovery

While the open object has unsaved changes, the app keeps a recovery copy of it. The copy is
updated about every two seconds if anything has changed, and is deleted once the changes are
saved or discarded.

A running app holds a lock on its copy. If the app finds a copy at startup that nothing
holds, a crash must have left it behind. The app mentions such a copy once, in a notice, and
lists it in the Restore menu while it is among the ten newest. Copies that were never
finished are removed. At startup the app reads only the description of each copy, and it
reads the mesh only when the copy is restored. A restored copy is kept until the app has
made a new one of its own.

Objects and recovery meet in only one place, `Drafts`. It provides the open object's current
state if there are unsaved changes, and accepts requests to restore a copy. Such a request
first asks about any changes that would be lost. Apart from this, recovery and objects know
nothing about each other.

A copy is a folder in which the mesh has its own file, so saving a change does not write the
mesh again. If the object's own file is newer than the copy, the menu says so, and the
restored object is saved as a separate file.

`Store` holds the rules, which are the same on every platform. Only the location of the
folders differs, and `Place` handles that. On disk, copies are in the user's data folder,
and each is held with a locked file. In a browser, they are in the site's IndexedDB, and
each is held with a Web Lock, which the browser releases when the page ends.

## Commands and history

Everything done to the object is a `Command`, expressed as data: opening, importing, saving,
exporting, and every edit to the pipeline. All commands are carried out in one place,
`command::run`, which answers with an `Outcome` or a `UserError`. A command contains
everything it needs, so it never opens a dialog or asks a question.

The history is made by comparing the steps before and after each command. The steps are also
compared at the end of each frame, to catch edits that were made in other ways, such as in
the script editor. Every change is therefore recorded in the same way, along with whether
the user or an agent made it. Quick successive changes to the same name, value or script
count as one change.

## The editor

The top bar, the pipeline and script panels and the toolbar are drawn with `bevy_egui`,
which only the app uses. Buttons and keys send commands as messages. File dialogs and the
question about unsaved changes come before the command is sent. The question comes last,
after a file has been picked, so that the answer applies to the object as it is at that
moment. Only one dialog or question is open at a time.

Everything that opens over the window to ask something goes through `dialog::modal`. Only
the topmost one receives key presses, and the app's own shortcuts do not work until all of
them are closed.

The keymap is a single table that lists the app's actions and their keys. Keys and buttons
both send the same `Action`s, so nothing can be done only from the keyboard.

Each control has one place, which depends on what it affects. Controls for the whole object
and for the app itself are in the top bar, and controls for the steps are in the pipeline
panel. The toolbar of the 3D view controls what the view shows, and the view's corner shows
measurements. The script editor can also be moved to its own window, which has the same
contents and shortcuts. Only the app's main window asks to quit when you close it.

## Exports and measuring

- **Meshes** are made from the result with naive surface nets, and written as STL, OBJ or
  glTF. `src/output/units.rs` decides which unit each format is in, and what the user is
  told. They are not manifold where two sheets of the surface pass through one cell.
- **Slices** are PNGs, one for each layer of the grid, in one zip. The command line and the
  control server can also write them as separate files, so that an agent can look at them.
- **Measuring** uses `Field` in `distill_core`, which works on a copy of the field. It can
  give the field's value at any point, the box around the solid in a region, its volume, and
  where a ray crosses the surface. It can also describe the overall shape: the pieces, what
  the solid rests on, and its cross sections. This tells an agent much of what a picture
  would. Measuring reads only the bricks where it can, but gives the same answers as reading
  the whole grid of voxels.

## Command line

A command says what to open and what to do with it, and `--headless` says whether to do it
without a window. The code keeps the two separate as well. A job (exporting or measuring)
runs the same way with or without a window, using the same commands and measuring code as
the window and the control server. Only jobs can be headless, because the app would have
nothing to do without one. [CLI.md](../CLI.md) describes each command.

## Control server

Every window has a control server, so that an agent can join in what a person has open. It
listens on a local socket and not on a network port, because any web page that is open on
the computer could reach a port. The sockets of all windows are in one folder that only the
user can open, which is also how clients find the windows.

Bevy's remote protocol runs the methods, but only distill's own can be called. Bevy's could
change anything in the app. The parameters and answers are the types in `distill_protocol`.
[DRIVING.md](../DRIVING.md) lists the methods.

The user can turn off agents in the settings. A window then still answers, but only to say
so. If it could not be found instead, an agent would take it for closed and try to open
another. The settings are in one small file, which every window and every MCP server reads
again each time it matters, so a change applies to all of them without a message between
them. Saving only replaces what the user changed, because another window or a newer version
of distill may have written the rest.

An agent does not replace files that it did not write, unless its command says to
`overwrite`. Without that, it can only save the open object to the object's own file, and
export again to files that agents exported from the same window, and only while nobody else
has changed them. The window remembers a hash of what it read or wrote for this. The user
can replace any file, as the file dialogs ask first. `Writer` decides all of this, and every
save and export goes through it. It claims the names of all new files before it writes the
first, so that an export does not stop halfway because of a name. Just before it puts a file
in its place, it checks again that nobody else has written there.

A client can run in another folder than the window, so the same relative path could mean two
different files. Each request therefore says which folder its client runs in, and the app
makes the paths in it absolute before it does anything. Every type of parameters lists its
paths, and does not compile if it leaves out a field.

The status reports where a field is not exact: it names each step that leaked past its
bricks, and says if the grid was coarsened to fit the brick budget.

`distill/render` draws with a separate camera, onto render layers that contain only its
subject, so the editor and the window's view do not appear in the picture. It frames the
whole solid, or the part of it in a region. To frame a part, it narrows the lens instead of
moving closer, because a camera close to one part could end up inside another.

## MCP server

The MCP server is in the same program as the app, and runs in a process of its own for each
agent. It only remembers which window its agent uses, and opens one if there is none. The
window is a separate process that outlives the server. Many MCP clients start servers
without the variables that name the display, so on Linux the server asks systemd for them.

What only works on the agent's own computer is kept apart from the tools, in the module
`local`: finding, choosing and opening windows, and calling them. A server that runs
elsewhere would need the same tools, but another way to reach the app.

The server has no other logic of its own. Each tool is a call to the control server, and its
schema comes from `distill_protocol`, so the tools always match what the app accepts. The
server polls the status so that it can answer a command once the pipeline has settled, and
delays exports, renders and measurements until then. The answer to a command contains what
it did and what went wrong, but not the full status. The status grows with every step, and
an agent would pay to read it again after every change.

The server's resources are the script library, the ready-made steps and the modelling
guides. All are built into the program, so agents can read them when no window is open.
Agents read one guide before any modelling. It lists the other guides and when to read each,
so an agent spends context only on the guides its task needs, no matter how many there are.
A tool returns the same pages, because some clients, and the sub-agents of others, cannot
read resources.

## Code

| Part | Where |
| --- | --- |
| Commands | `src/command.rs`, with their types in `crates/distill_protocol/src/command.rs` |
| Open object | `src/object.rs`; opening and saving in `src/object/files.rs`, importing a mesh and what a file is in Bevy in `src/object/file.rs`, the file itself in `crates/distill_core/src/object.rs`, and how it is written in `object/format.rs` there |
| Recovery | `src/recovery.rs`; the Restore menu and its notice in `src/ui/restore_menu.rs`; when to look for changes in `src/recovery/timing.rs`; the copies in `src/recovery/store.rs`, on disk (`disk.rs`) or in a browser (`browser.rs`); `Drafts` in `src/object/drafts.rs` |
| Step edits | `src/object/steps.rs`; what the user is typing, before it is put in, in `src/object/editing.rs` |
| History | `src/object/history.rs` |
| Dialogs and the window's title | `src/ui/object_window.rs`; how they look in `src/ui/dialog.rs`; the user's files and the dialogs that pick them in `src/files.rs`, on disk or in a browser |
| Editor | `src/ui/editor.rs`: its panels in `src/ui/editor/layout.rs`, toolbar in `src/ui/editor/toolbar.rs`, view cube in `src/ui/editor/view_cube.rs`, key in `src/ui/editor/legends.rs`, window for adding a step in `src/ui/editor/library.rs`, library functions beside the script in `src/ui/editor/layout/functions.rs`, fields to type in and their menu in `src/ui/editor/text_field.rs` |
| What may be wrong with the model | `src/warnings.rs`, drawn by `src/ui/warning_list.rs`, for the 3D view, the Export panel, the notice after an export and the status |
| The window's look | `src/ui/theme.rs` for text sizes, spacing and padding, `src/ui/theme/palette.rs` for colours, `src/ui/theme/icon.rs` for icons, and `src/ui/theme/parts.rs` for what panels and dialogs are built from |
| Dialog when the app starts with nothing | `src/ui/start.rs`; the examples in `src/object/examples.rs` and `assets/examples` |
| Clipboard | `src/ui/clipboard.rs`, and what a browser needs in `src/ui/clipboard/browser.rs` |
| Page for connecting an agent | `src/ui/connect.rs` |
| Settings | the page in `src/ui/settings.rs`, the file in `crates/distill_local/src/settings.rs`, and how it is written in `settings/format.rs` there |
| Notices over the 3D view | `src/ui/notice.rs` |
| Keys | `src/ui/keymap.rs`; the actions that they and the buttons ask for in `src/action.rs` |
| Size in reality | the dialog and the size in the top bar in `src/ui/editor/size.rs`, how lengths are written in `src/lengths.rs`, the field for one in `src/ui/length_field.rs`, setting it in `src/object/size.rs`, how long a unit is in `crates/distill_core/src/model_unit.rs` |
| Exports | `src/output.rs`, with the Export panel in `src/ui/export_panel.rs`; surface nets in `crates/distill_core/src/surface_nets.rs` |
| Writing files, and what agents can replace | `src/files/writer.rs` |
| The folders that distill uses, on each system | `crates/distill_local/src/folders.rs` |
| Measuring | `src/measure.rs`, asking `crates/distill_core/src/field.rs` |
| Command line | `src/cli/launch.rs` reads it, `src/cli/job.rs` carries out a job, `src/cli/headless.rs` is the app without a window |
| Control server | `src/remote.rs`, with its larger methods and its socket in `src/remote/`; what the app and its clients share of the connection in `crates/distill_local/src/connection.rs`, with the window's side of it in `server.rs`, and what they send in `message.rs` and `paths.rs` in `crates/distill_protocol/src/` |
| MCP server | windows in `crates/distill_mcp/src/local/`, tools in `crates/distill_mcp/src/tools.rs`, resources in `crates/distill_mcp/src/resources.rs`, guides in `crates/distill_mcp/skill/` |
