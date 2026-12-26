# The app and its clients

How the open object is changed, saved and exported, and who can ask for it, part of the
[architecture](../ARCHITECTURE.md).

```mermaid
flowchart LR
    editor["Editor and keys"] --> run["command::run"]
    cli["Command line"] --> run
    client["MCP client<br/>e.g. Claude Code"] -->|"stdio"| mcp["distill_mcp"]
    mcp -->|"HTTP"| server["Control server"]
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

The app works on one object at a time, held in the `OpenObject` resource: the model's
entity, its pipeline and the source mesh. Opening or importing spawns a new model in place
of the old, scaled on screen so its longest side is 2 units; its own units do not change.

An object file, a `.distill`, is a zip, so it opens anywhere and other programs can unpack
it. In it are:

- `object.ron`: a format version and the pipeline's steps with their whole scripts. Strings
  are written unescaped, so scripts read line by line.
- `mesh.glb`: the source mesh, unless the object has none. It is only positions and
  triangles, whichever format it was imported from: corners in the same place are joined,
  and all of a glTF's scene is one mesh. Being glTF, it can hold colours and textures later.

A mesh is much smaller there than as text, and is an entry of its own, apart from the steps
that change far more often.

## Recovery

While the open object has unsaved changes, a copy of it is kept, written about every two
seconds if anything changed. It goes once they are saved or discarded. The app holds its
copy for as long as it runs, so one that nothing holds when the app starts was left by a
crash. It is told of once, in a notice, and is in the Restore menu while it is among the ten
newest; one that was never finished is removed. Only what is said of a copy is read at the
start, and its mesh once it is restored. It is then kept until the app has a copy of its
own.

The object and recovery meet in one place, `Drafts`: the open object as it is, if it has
unsaved changes, and asking to put one back, which first asks about changes it would lose.
Recovery knows nothing else of objects, and objects nothing of it. A copy is a folder with
the mesh in a file of its own, so a change writes the rest and not the mesh. If the object's
own file is newer than the copy, the menu says so, and what is restored is saved as another.

The rules are the same everywhere, in `Store`. Only where the folders are differs, `Place`:
on disk, in the user's data folder, each held by a locked file; in a browser, in the site's
IndexedDB, each held by a Web Lock, which the browser lets go of when the page ends.

## Commands and history

Everything done to the object is a `Command`, as data: open, import, save, export, and each
edit to its pipeline. `command::run` is the one place each is carried out, answering with an
`Outcome` or a `CommandError`. A command has all it needs, so it never opens a dialog or
asks a question.

History comes from comparing the steps after each command, and at the end of each frame for
edits made otherwise, such as in the script editor. So every way of changing them is
recorded alike, with who made it, the user or an agent. Quick changes to one name, value or
script are one change.

## The editor

The top bar, the pipeline and script panels and the toolbar are drawn with `bevy_egui`, used
by the app only. Their buttons and the keys send commands as messages. The dialogs and the
unsaved-changes question come before a command is sent. The question comes last, once a file
is picked, so its answer is about the object as it is; only one of them is open at a time.

Everything that opens over the window and asks something goes through `dialog::modal`. Only
the one on top has the keys, and the app's own shortcuts wait until none is open.

One table, the keymap, lists the app's actions and their keys. Keys and buttons both send
its `Action`s, so nothing works only by keyboard.

Each control has one place, by what it acts on: the object as a whole in the top bar, the
steps in the pipeline panel, what the 3D view shows in its toolbar, and what it measures in
its corner. The script editor can also be in a window of its own, which draws the same
contents and takes the same shortcuts; only the app's own window asks to quit when closed.

## Exports and measuring

- **Meshes** come from naive surface nets over the result, written as STL or OBJ. They are
  not manifold where a cell holds two sheets of the surface.
- **Slices** are PNGs, one per layer of the grid, in one zip. The command line and the
  control server write them as files of their own when asked, for an agent to look at.
- **Measuring** asks `distill_core`'s `Field` about a copy of the field: its value anywhere,
  the box around the solid in a region, its volume, where a ray crosses the surface, and its
  shape as a whole: its pieces, what it rests on and its cross sections, which tell an agent
  much of what a picture would. The answers are those of the whole grid of voxels, though it
  reads only the bricks where it can.

## Command line

A command says what to open and what to do on it, and `--headless` whether to do without the
window. The two are apart in the code as well: a job (exporting or measuring) runs the same
way in either, through the same commands and measuring as the window and the control server.
Only a job can be headless, as without one there would be nothing to do. [CLI.md](../CLI.md)
describes each.

## Control server

The `remote` feature adds Bevy's remote protocol on localhost:15702, with `distill/` methods
beside Bevy's own. They read and answer with `distill_protocol`'s types.
[DRIVING.md](../DRIVING.md) lists them.

The status says where a field is not exact: each step that leaked past its bricks, and a
grid coarsened to fit the brick budget. `distill/render` draws from a camera of its own,
onto render layers that hold only its subject, so the editor and the view are not in the
picture. It frames the solid there is, or the part of it in a region, by narrowing its lens
rather than coming closer, as a camera close to a part could stand inside another.

## MCP server

The MCP server holds no state and no logic of its own. Each tool is a call to the control
server, with its schema from `distill_protocol`, so tools cannot drift from what the app
reads. It polls the status to answer a command once the pipeline has settled, and to hold
exports, renders and measuring until then. A command's answer holds what it did and what
went wrong rather than the status, which grows with every step and which an agent would pay
to read again on every change.

Its resources are the script library and the ready-made steps, read from the app, and the
modelling guides, built into the server so a client gets them with the app running or not.
One guide is read before any modelling and lists the others by when to read them, so an
agent spends its context only on those its task needs, however many there come to be. A tool
gives the same pages, as some clients, and the sub-agents of others, cannot read resources.

## Code

| Part | Where |
| --- | --- |
| Commands | `src/command.rs`, with their types in `crates/distill_protocol/src/command.rs` |
| Open object | `src/object.rs`; opening and saving in `src/object/files.rs`, importing a mesh and what a file is in Bevy in `src/object/file.rs`, the file itself in `crates/distill_core/src/object.rs` |
| Recovery | `src/recovery.rs`; when to look for changes in `src/recovery/timing.rs`; the copies in `src/recovery/store.rs`, on disk (`disk.rs`) or in a browser (`browser.rs`); `Drafts` in `src/object/drafts.rs` |
| Step edits | `src/object/steps.rs` |
| History | `src/object/history.rs` |
| Dialogs and the window's title | `src/object/window.rs`; how they look in `src/dialog.rs`; the user's files and the dialogs that pick them in `src/files.rs`, on disk or in a browser |
| Editor | `src/editor.rs`: its panels in `src/editor/layout.rs`, toolbar in `src/editor/toolbar.rs`, view cube in `src/editor/view_cube.rs`, key in `src/editor/legends.rs`, window for adding a step in `src/editor/library.rs` |
| Notices over the 3D view | `src/notice.rs` |
| Keys | `src/keymap.rs` |
| Exports | `src/output.rs`, with the Export panel in `src/output/panel.rs`; surface nets in `crates/distill_core/src/surface_nets.rs` |
| Measuring | `src/measure.rs`, asking `crates/distill_core/src/field.rs` |
| Command line | `src/launch.rs` reads it, `src/job.rs` carries out a job, `src/headless.rs` is the app without a window |
| Control server | `src/remote.rs`, with its larger methods in `src/remote/` |
| MCP server | tools in `crates/distill_mcp/src/tools.rs`, resources in `crates/distill_mcp/src/resources.rs`, guides in `crates/distill_mcp/skill/` |
