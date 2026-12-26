# Using distill

How to work with models in distill's window. [CLI.md](CLI.md) covers working without one,
and [GLOSSARY.md](GLOSSARY.md) the words used here.

- [Objects](#objects)
- [The pipeline](#the-pipeline)
- [Scripts](#scripts)
- [Looking inside and measuring](#looking-inside-and-measuring)
- [Exporting](#exporting)
- [Size and detail](#size-and-detail)
- [Controls](#controls)

## Objects

The app works on one object at a time: a mesh and the pipeline run on it, saved together in
a `.distill` file with the source of every script, so it opens anywhere. Started with no
file, the app opens empty. From the **File** menu, open an object, import an OBJ, STL or
glTF mesh, such as those in `assets/models`, or start a new object. The
[command line](CLI.md) can do each as it starts the app.

A glTF (`.glb` or `.gltf`) can hold a whole scene: its meshes come in as one, placed as in
the scene the file opens on. One with a skeleton comes in posed as the file has it.
Animation, materials and hidden nodes are left out. One compressed with Draco or Meshopt, or
with GPU instances, is refused: export it without. Its other files must be in its folder.

A new object has no mesh: its steps add the shapes. Its first step starts as a ball, and the
same script adds one to whatever other steps have made:

```wgsl
import distill::sdf::{op_union, sphere};

override radius: f32 = 0.5;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return op_union(d, sphere(p, radius));
}
```

Put another shape from the [library](../crates/distill_gpu/src/shaders/sdf.wesl) in the
ball's place to add that instead. The object is worked on in a box about the origin, 2 units
a side unless you change **Work box** in the top bar. The box sets how fine the detail is,
so make it about the model's size; shapes can still reach past it.

The window's title marks unsaved changes with `*`, and the app asks before losing them.
Should it crash, or be stopped from its terminal, they are under **Restore**, at the top of
the window, when it next starts, but for the last few seconds'. A notice says so once and
goes by itself; they stay there for a week, or until you restore or discard them. Restored
changes are still not saved: the object's own file is as you left it until you save. If you
have saved the object since, it says so, and asks where to save what it restores. If it
cannot read a copy, it says why and where the copy is. The list of changes to undo is not
kept. In a browser the same goes for a tab that crashes, reloads or is closed with changes
not saved.

## The pipeline

A pipeline is a list of steps run in order, each reading what the one before left. In the
panel on the left you add and switch off steps, preview the model as any step leaves it (the
eye), and select one to rename, move or remove it. Every change shows as soon as the steps
have run again.

Undo and Redo, in the top bar, take back and put back changes to the steps, their scripts
and their values. The clock beside them lists every change since the object was opened,
marking those an agent made; click one to go back, or forward, to just after it.

**+ Add step**, or A over the 3D view, opens a window of steps to add, each with a picture
of what it does. Type a few letters to find one, pick it with the arrows and press Enter, or
click it; the categories down the side show one kind at a time. **Blank script** adds one to
write yourself.

A shape, such as a ball or a cylinder, has an **operation**: Union adds it to the model,
Subtraction cuts it away, and Intersection keeps only what is inside it. A peg and the hole
for it are the same step. It starts at the top of the model, where it shows; set `x`, `y`
and `z` to move it.

The steps are ready-made scripts, but for **True distances**, which is built in as no script
can do it; the icon before a step says which kind it is. A ready-made step's values start at
sizes and places that suit the model as it is then, and do not follow it afterwards. It is
your own once added: change its values or its script as you like.

## Scripts

Select a step to edit its script in the panel along the bottom; a built-in one has none, and
the panel on the left says what it does. A script is a WESL function that returns the new
distance at a point `p`, given the distance `d` the steps before left there, negative inside
the solid. Its `override` declarations are its parameters:

```wgsl
override amount: f32 = 0.05;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amount;  // grows the model by `amount`
}
```

Each parameter has a field on the left, below the steps: drag it, or click to type. Hover
over its name to read the comment above it in the script. `@choices(Union, Subtraction)`
before a `u32` or `i32` one makes its field a list, whose names stand for 0, 1 and on. The
model follows as you drag, and a whole drag is one change to undo. The arrow beside a value
goes back to the script's own. A value whose parameter is no longer in the script stops the
step until you remove it.

Scripts import what they need from the `distill` library: shapes and ways to combine, hollow
and cut them (`distill::sdf`), ways to turn, place, mirror, repeat, twist and bend shapes or
the model (`distill::space`), noise (`distill::noise`), patterns to texture a surface with
(`distill::pattern`), and reading and smoothing the field (`distill::script`). The examples
in `assets/scripts` show what they can do.

A script that does not compile shows its error beside the line it is on, and its last
version that did keeps running. A parameter that needs a value is marked the same way, and
so is a step whose surface may have holes. The first is also beside the step's name: click
it to go to its line.

Drag the edge of either panel to resize it, or past its smallest size to hide it. The
buttons at the right of the top bar show and hide them too. The button in the script panel's
corner moves the script to a window of its own, such as on another screen; close that
window, or press its button, to put the script back.

## Looking inside and measuring

The toolbar at the top of the 3D view holds the tools for inspecting the result:

- **Source mesh** (M): shows the mesh the object was made from in the result's place, and
  the result again, to see what the steps changed. The tools for the result wait meanwhile.
- **View mode**, one of:
  - Shaded: the surface.
  - Thin walls: marks walls thinner than the thickness set beside it, such as a printer's
    thinnest wall, red where thinnest.
  - Step count: colours each ray by how many times it sampled the field, to see where
    drawing is costly.
  - Sign: an x-ray shading each ray by how much of it is inside the solid, so cavities,
    walls and stray specks show without a section. Red marks where the inside reaches the
    grid's edge, a sign error from a mesh with holes.
- **Section**: cuts the model with a plane to show inside it, such as a hollow's wall. The
  buttons set it square to X, Y or Z, flip which side is cut away and move it, and the
  colours beside them say what they mark. In the 3D view, drag its arrow to move it and its
  rings to tilt it. A rectangle on the plane marks the solid it cuts, and the corner of the
  3D view gives its size.
- **Ruler**: click two points on the surface for the distance between them and its X, Y and
  Z parts. Hovering shows the coordinates of the point under the cursor; drag an end to move
  it. Hold Shift to keep the line along X, Y or Z.
- **Thickness**: hover the surface to see the wall there and the gaps either side of it,
  along the surface's normal; click to keep it, read again as the model changes. On a
  section's cut face it measures across the wall the cut shows.
- **Light from the camera**: has the lights follow the camera, so whatever you look at is
  well lit. Otherwise they stay where they are, brightest on the model's front.
- **Floor**: shows or hides the grid under the model's lowest point. Its lines are in model
  units, spread out by tens as you zoom out; hover the button for how far apart they are.
  The red line is where Z is 0 and the blue one where X is 0. From below, the floor is not
  drawn, so you can see what the model stands on.

The cube in the top right corner shows which way you are looking. Click a side, an edge or a
corner to look from there, drag it to turn the model, or click an arrow to turn it an eighth
of the way round. The lines along it are the model's X, Y and Z. The camera button under it
has the front, side and top views, and frames the model.

The bottom left corner of the 3D view shows the model's size and volume, the size of the
solid the section cuts, and the colours of the view mode. Hover any of them for what it
means.

Warnings show there too, over the size, when the model is cut off at a side, has less detail
than set to fit in memory, or may have holes or missing parts. Hover one for what to do.

## Exporting

Export (Ctrl + E, or the button in the top bar) opens a panel to pick a format in:

- **STL** for 3D printing, or **OBJ** for modelling. The export button then asks for the
  file to write.
- **PNG slices** (Ctrl + Shift + E opens the panel on them): an image for each layer of
  voxels, showing the inside and outside, the signed or absolute distance, or one image of
  the surface seen from above. The export button then asks for the file to write: a zip of
  the images, such as `cow_occ.zip`, or a PNG if there is only one.

It keeps the format and the folder until the app closes, and waits for the steps to finish
before it writes. A note says what was saved and where.

In a browser, exporting and saving download the file instead, to wherever the browser keeps
downloads. A page cannot tell whether a download was cancelled, so an object counts as saved
once its download starts. Until then, the browser asks before it closes the tab. A `.gltf`
that needs other files beside it cannot be imported there: use a `.glb`.

## Size and detail

Sizes are in model units, the mesh's own if there is one.

The model is held on a grid of voxels, as many as a cube of 512 a side has, spent on the box
around the mesh. Details thinner than about two voxels are lost. Steps that grow or move the
model get room around it by themselves.

A spinner turns in the bottom right corner while a change is worked out. Until it goes, the
view may still show the model as it was before.

The voxels are coarser for a model whose surface would take more memory than its budget, 256
MiB, or whose result reaches far past the mesh. A result with no end on some side, such as a
ground plane, is cut at the grid's edge.

## Controls

| Input | Action |
| --- | --- |
| Left-drag | Orbit around the model |
| Right-drag, middle-drag or Shift + left-drag | Pan |
| Wheel | Zoom towards the point under the cursor |
| Ctrl + N | Start a new object |
| Ctrl + O | Open an object |
| Ctrl + S | Save the object; Ctrl + Shift + S saves it under another name |
| Ctrl + Z | Undo a change to the steps; Ctrl + Shift + Z redoes it |
| Ctrl + E | Export the result |
| Ctrl + Shift + E | Export the result, starting with PNG slices |
| F | Frame everything shown |
| Numpad 1, 3, 7 | Front, side and top views |
| M | Show the source mesh in place of the result, or the result again |
| ? | Show or hide the list of controls |

Ctrl is ⌘ on a Mac. The mouse moves the camera only over the 3D view, and single keys (F, M,
the numpad, ?) work only there and while no text field has the keyboard; click outside the
panel to give them back. Ctrl + Z in the script editor undoes typing there instead.
