# Using distill

This page explains how to work with models in distill's window. To work without a window,
see [CLI.md](CLI.md). [GLOSSARY.md](GLOSSARY.md) defines the terms used here.

- [Objects](#objects)
- [The pipeline](#the-pipeline)
- [Scripts](#scripts)
- [Looking inside and measuring](#looking-inside-and-measuring)
- [Exporting](#exporting)
- [Working with an agent](#working-with-an-agent)
- [Size and detail](#size-and-detail)
- [Controls](#controls)

## Objects

The app works on one object at a time. An object is a mesh and the pipeline that runs on it.
Both are saved in one `.distill` file, along with the source of every script, so the file
opens on any computer. If you start the app without a file, it asks how you want to start:
open an object, start a blank one, import an OBJ, STL or glTF mesh, such as those in
`assets/models`, or look at an example. An example opens as a copy of your own, to take
apart and change. The **File** menu has the same choices, except for the examples. You can
also do any of these from the [command line](CLI.md) when you start the app.

A glTF file (`.glb` or `.gltf`) can hold a whole scene. distill imports the scene that the
file opens on, and joins its meshes into one, each in its place. A mesh with a skeleton is
imported in the pose stored in the file. Animations, materials and hidden nodes are left
out. distill cannot import files that use Draco or Meshopt compression or GPU instances, so
export the file without them. If a glTF refers to other files, keep them in the same folder.

A new object has no mesh, and its steps add the shapes. It starts with one step that adds a
ball. You can use the same script in a later step to add a ball to what the other steps have
made:

```wgsl
import distill::sdf::{op_union, sphere};

override radius: f32 = 0.5;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return op_union(d, sphere(p, radius));
}
```

To add a different shape, replace the ball with another one from the
[library](../crates/distill_script/src/shaders/sdf.wesl). You model inside a box around the
origin, which is 2 units on each side unless you change **Work box** in the top bar. The
size of the box determines how fine the detail is, so make it about as large as the model.
Shapes can still extend past it.

A `*` in the window's title means that you have unsaved changes. The app asks before you
lose them.

### Restoring changes after a crash

If the app crashes or is stopped from its terminal, you can get your unsaved changes back,
except for those from the last few seconds. The next time the app starts, a notice tells you
about them once and then disappears. It comes instead of the question how you want to start.
The changes stay in the **Restore** menu at the top of the window until you restore or
discard them. The menu keeps the ten most recent copies.

Restored changes are still unsaved, so the object's own file does not change until you save.
If the file was saved after the copy was made, the app tells you, and asks where to save the
restored version. If the app cannot read a copy, it tells you why and where the copy is. The
undo history is not restored.

In a browser, the same applies if a tab crashes, reloads or is closed while you have unsaved
changes.

## The pipeline

A pipeline is a list of steps that run in order. Each step reads what the previous one
produced. In the panel on the left you can add steps, switch them off, and click the eye to
preview the model as it is after any step. Select a step to rename, move or remove it. A
change shows as soon as the steps have run again.

Undo and Redo in the top bar apply to changes to the steps, their scripts, modules and
values. The clock next to them lists every change since the object was opened, and marks the
changes made by an agent. Click a change to go back or forward to the moment just after it.

To add a step, click **+ Add** at the top of that panel, or press A with the cursor over the
3D view. This opens a window with a picture of what each step does. Type a few letters to
search, choose a step with the arrow keys and press Enter, or click it. The categories on
the side show one kind of step at a time. Choose **+ Script** to write a step yourself.

Shapes such as balls and cylinders have an **operation**. Union adds the shape to the model,
Subtraction cuts it away, and Intersection keeps only the part of the model inside the
shape. You can therefore use the same step for a peg and for the hole it fits into. A new
shape starts at the top of the model, where you can see it. Set `x`, `y` and `z` to move it.

All of these steps are ready-made scripts except **True distances** and **Remove crumbs**,
which are built in because a script cannot do what they do. The icon next to each step shows
which kind it is. A ready-made step starts with sizes and positions that suit the model at
that moment, and they do not adjust if the model changes later. Once you have added a step,
you can change its values and its script as you like.

## Scripts

Select a step to edit its script in the panel at the bottom. A built-in step has no script,
so the panel on the left describes what it does instead, below its values if it has any. A
script is a WESL function that runs at each point `p`. It receives `d`, the distance that
the previous steps produced at that point, and returns the new distance. Distances are
negative inside the solid. The script's parameters are its `override` declarations:

```wgsl
override amount: f32 = 0.05;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - amount;  // grows the model by `amount`
}
```

Each parameter has a field on the left, below the steps. Drag the field, or click it to type
a value. Hover over the parameter's name to read the comment above it in the script. The
model updates while you drag, and the whole drag counts as one change for undo. Changing a
field changes the number in the script, and changing the number in the script changes the
field.

A parameter can also be worked out from others, such as
`override inner: f32 = outer * 0.8;`. Its field is grey and shows the formula, which you can
only change in the script.

To show a `u32` or `i32` parameter as a list, put `@choices(Union, Subtraction)` before it.
The names stand for 0, 1 and so on.

To give a length a unit, put `@unit(mm)` before it. It can also be `cm`, `m`, `in`, or
`model` for model units. The field then has a list of units, and the script gets the value
in model units, whichever is picked. For a length in the script itself, import `mm`, `cm`,
`metres` or `inches` from `distill::script`: `d - mm(2.0)` makes the model 2 mm thicker.

To guide a number, put any of these before it:

- `@min(0.0)` and `@max(1.0)`: the least and the most the field goes to.
- `@nudge(0.05)`: what it changes by as you drag it.

Write them in the value's own unit: an angle's are in radians. For a `u32` or `i32`, use
whole numbers. They are for the field, and for agents setting values. The script itself can
hold any value.

Scripts can import these modules from the `distill` library:

- `distill::sdf`: shapes, flat outlines to give a thickness, and ways to combine, hollow and
  cut them
- `distill::space`: ways to turn, place, mirror, repeat, twist and bend shapes or the model,
  and to lay shapes along a curve
- `distill::noise`: noise
- `distill::pattern`: patterns for texturing a surface
- `distill::lattice`: rods, a gyroid and a honeycomb, to fill a model with or make one of,
  and a web of strands along a surface
- `distill::script`: functions for reading and smoothing the field

An object can also have modules of its own, for sizes and functions that several steps need.
A script imports from the module `wheel` with `import object::wheel::radius;`. When a module
changes, every step that uses it follows. Undo and the history include modules, and they are
saved with the object.

To add a module, click **+ Add** and choose **+ Module**. It gets a name such as `module_1`.
The modules are listed above the steps. Select one to see its values, rename it, edit its
text in the panel at the bottom, or remove it. A step that still uses a removed module no
longer compiles, until you undo that or change the step.

To rename a module, type in the field with its name and press Enter. The steps and modules
that import it are changed to use the new name. If one of them has a syntax error, the
module keeps its name, and a message says what to fix first.

The steps and modules that use the selected module are highlighted in the lists. One that
does not compile may not be highlighted until it does. A step also shows the values that it
uses of each module, below its own, under a line with the module's name. Click the name to
go to the module. Changing one of these values changes it in the module, and so for every
step.

To find a function, click **Functions** at the top of the script panel. Type what you want,
such as "hole" or "round", and click a function to see what it does and how to use it.
**Copy call** copies a call of it, to paste in your script and fill in its inputs. It uses
the function's full path, so you do not have to import it. **Copy example** copies a whole
script that works.

The examples in `assets/scripts` show what they can do.

If a script does not compile, the error is shown next to the line that caused it. The model
then stays as it was when all steps last worked, and changes to other steps do not show
either. The corner of the 3D view says so. Until you fix the step, switch it off or undo the
change, the model cannot be exported, and its size cannot be set. The script panel also
marks parameters that need a value, and steps whose surface may have holes. The first
problem is shown next to the step's name too. Click it to go to its line.

To resize either panel, drag its edge. To hide it, drag the edge past the panel's smallest
size. The buttons at the right of the top bar also show and hide the panels. The button in
the corner of the script panel moves the script to its own window, for example to put it on
another screen. To put it back, close that window or press its button.

## Looking inside and measuring

The buttons on the left of the toolbar, at the top of the 3D view, choose what you see:
**Field** is what the steps made, **Mesh** is the triangles that an export would write, and
**Source** is the mesh the object was made from. Press M to switch between the field and the
source, and see what the steps changed. The rest of the toolbar has the tools for what you
see. For the field, these are:

- **View mode**, one of:
  - Shaded: shows the surface.
  - Thin walls: marks walls that are thinner than the thickness set next to it, such as the
    thinnest wall your printer can make. The thinnest parts are red.
  - Step count: colours each ray by how many times it sampled the field, which shows where
    drawing is slow.
  - Sign: an x-ray view that shades each ray by how much of it is inside the solid. It shows
    cavities, walls and stray specks without a section. Red marks places where the inside
    reaches the edge of the grid, which is an error caused by a mesh with holes.
- **Section**: cuts the model with a plane to show what is inside, such as the wall of a
  hollow model. The buttons align the plane with X, Y or Z, move it, and flip which side is
  cut away. The colours next to them explain what is marked. In the 3D view, drag the arrow
  to move the plane and the rings to tilt it. A rectangle on the plane marks the solid that
  it cuts, and the corner of the 3D view shows the size of that solid.
- **Ruler**: click two points on the surface to measure the distance between them, and its
  X, Y and Z parts. When you hover, it shows the coordinates of the point under the cursor.
  Drag an end to move it. Hold Shift to keep the line along X, Y or Z.
- **Thickness**: hover over the surface to see the thickness of the wall there and the size
  of the gaps on either side, measured along the surface's normal. Click to keep a
  measurement, which then updates as the model changes. On the cut face of a section, it
  measures across the wall that the cut shows.
- **Light from the camera**: makes the lights follow the camera, so that whatever you look
  at is well lit. Otherwise the lights stay in place and are brightest on the front of the
  model.

For the mesh that an export would write, these are:

- **Standard** and **Sharp edges**: which of the [two kinds of mesh](#exporting) you see.
  This does not change what the Export panel is set to.
- **Wireframe**: draws the edges of the triangles. They fade out where the triangles are too
  small to tell apart.
- **Problems**: lists what is wrong with the mesh. Click a kind of problem to put a ring
  around each place that has it. The arrows then move the camera from one place to the next,
  starting with the largest. Open, crowded and turned edges, and crossings, can keep another
  program from seeing a clean solid. Most folds are too small to see, but a CAD program may
  refuse them. Slivers are harmless in most programs. You cannot edit the triangles
  themselves. What helps is to change a step, or to use the standard mesh.

The mesh is made again each time the model changes. In a browser, a large one takes a few
seconds, and the page can move less smoothly meanwhile.

For the source mesh, there is only the **Wireframe**.

All three have the **Floor**, a grid under the model's lowest point. The spacing of its
lines is in model units, and grows in powers of ten as you zoom out. Hover over the button
to see the current spacing. The red line is where Z is 0, and the blue line is where X is 0.
The floor is not drawn when you look from below, so that you can see the underside of the
model.

The cube in the top right corner shows which way you are looking. Click a side, edge or
corner of the cube to look from there. Drag the cube to turn the model, or click an arrow to
turn it by an eighth of a full turn. The lines along the cube are the model's X, Y and Z
axes. The camera button below the cube offers the front, side and top views, and can frame
the model.

For the field, the bottom left corner of the 3D view shows the size and volume of the model,
the size of the solid that the section cuts, and the colours of the view mode. Hover over
any of them for an explanation.

Warnings appear above the size. They tell you when the model is cut off at a side, when it
has less detail than you set because it has to fit in memory, and when it may have holes or
missing parts. Hover over a warning to see what you can do about it.

## Exporting

Press Ctrl + E, or click Export in the top bar, to open a panel where you choose a format:

- **STL** for 3D printing, **glTF** for games, the web and Blender, or **OBJ** for other 3D
  software. The export button then asks where to save the file.
- **PNG slices**: one image for each layer of voxels, showing the inside and outside, the
  signed distance or the absolute distance. You can also export a single image of the
  surface seen from above. The export button then asks where to save a zip of the images,
  such as `cow_occ.zip`, or a PNG if there is only one image. Press Ctrl + Shift + E to open
  the panel with this format selected.

For a mesh, you also choose how its edges come out:

- **Standard** makes the mesh from the voxels, and works for every model. distill stores how
  far the surface is at each voxel, and can only estimate what lies between two of them. An
  edge nearly always runs between voxels, so it comes out rounded, by about half a voxel. A
  higher resolution makes this smaller. Most prints do not show it.
- **Sharp edges** does not estimate. It runs your scripts again at the exact points where
  the mesh needs them, so edges stay sharp, and flat and round faces lie exactly where the
  scripts put them. Choose it for parts that have to fit together. It usually takes a few
  seconds longer. Several steps in a row that blur can take minutes or hours, and you can
  cancel the export in the panel.

Sharp edges does not work for a model that:

- **starts from an imported mesh**. distill turns the mesh into voxels when it opens it, and
  the steps work on those. What was between the voxels is lost, and there is no script to
  ask for it.
- **has a built-in step**, such as True distances or Remove crumbs. These work on all the
  voxels together, so they cannot give an answer for a single point between them. The panel
  names the step. If the model does not need it, switch it off and export again.

Details thinner than about two voxels are missing from both kinds of mesh, because the
voxels decide where there is a surface at all.

A mesh with sharp edges nearly always has some triangles that cut through each other, in
tiny places along the edges, so expect the note about the export to say that it is not a
clean solid. Some CAD programs refuse such a mesh. If yours does, or if your slicer
complains, export the standard mesh instead.

The panel also says which unit the file will be in, and warns you if other programs may show
the model at another size:

- **STL** is in millimetres, as slicers expect.
- **glTF** is always in metres, so other programs show the model at the size that you set.
- **OBJ** is in the unit that you chose for the size. The file cannot say which unit that
  is. Slicers take the numbers for millimetres, and Blender and most game engines for
  metres.

If the model has no size, its numbers stay as they are, so a model unit becomes a millimetre
in a slicer and a metre in a game engine. [Size and detail](#size-and-detail) explains how
to set the size.

If something may be wrong with the model, such as a part that is missing, the panel shows
the same warnings as the 3D view. You can still export it, and the note that tells you what
was saved repeats them.

The mesh itself is checked as well. If it has holes, or triangles that do not fit together
or cut through each other, the note says that it is not a clean solid. The file is saved all
the same, but a slicer or a CAD program may have to repair it. Hold the pointer over the
note to see what was found, or choose **Mesh** in the toolbar to
[see where](#looking-inside-and-measuring). Pick the same kind of mesh there as you
exported, **Standard** or **Sharp edges**, because each has problems of its own.

The panel remembers the format and the folder until you close the app. An export waits for
the steps to finish before it writes the file, and a note then tells you what was saved and
where.

In a browser, exporting and saving download the file to the browser's usual download
location. A web page cannot tell whether you cancelled a download, so an object counts as
saved as soon as its download starts. Until then, the browser asks before it closes the tab.
In a browser you cannot import a `.gltf` that needs other files, so use a `.glb` instead.

## Working with an agent

An agent, such as a coding agent, can model in distill while you watch, and you can both
change the same object. To set this up, press the robot in the top bar. The page that opens
has a request to give to your agent, which can then add distill by itself, and the settings
to add if you would rather do it yourself. You only have to do this once.

[Driving distill from outside](DRIVING.md#mcp-server) explains which window an agent uses.
Agents cannot use the website.

An agent does not replace your files when it saves or exports, unless it says explicitly
that it means to, which it is told to do only if you want that. It can save the object that
is open, if its file has not been changed elsewhere.

The gear in the top bar opens the settings. Those in the **Agents** tab, which the website
does not have, apply to every window at once:

- **Let agents use distill**: while this is off, no agent or script can use a window or open
  one. The windows stay open for you.
- **Most windows open at once**: agents cannot open another window once this many are open.
  Yours count too, but you can always open more.

## Size and detail

Sizes are in model units, which are the mesh's own units if there is a mesh.

To choose how large the model is in reality, click **Size** in the top bar and type one of
its sides, in millimetres, centimetres, metres or inches. The others follow. The object
keeps this size, and the top bar shows it:

- Exported meshes have it, and the Export panel says which unit they are in.
- The model's size, the ruler, the wall gauge and the thin walls view use the unit that you
  chose.
- Steps and their values are in model units, so the whole model scales, walls included. If a
  step makes the model larger afterwards, its size grows too.
- A length in millimetres or another real unit stays the same instead, such as a wall of 2
  mm.

Each length of a ready-made step has a list of units beside it. **unit** stands for model
units. Picking another unit converts the number, so the model stays as it is. Most lengths
start in model units, because the parts of a design should grow together. The thickness of a
wall, the distance of Offset and the radius of Drain hole depend on your printer or on what
has to fit, so they start in the unit of the model's size, if it has one.

While the model has no size, a model unit is taken for a millimetre. If a length in a real
unit changes how large the model is on the outside, the size can come out slightly different
from the one you set. Look at the top bar, and set it again if needed. If nothing is left of
a mesh, such as after an offset of -2 mm, you can still set a size. It is then the size of
the mesh as you imported it.

A glTF that you import has a size from the start, because it is always in metres. Without a
size, a mesh is exported in model units. PNG slices have one pixel for each voxel, whatever
the size is.

The model is held on a grid of voxels. By default the grid has as many voxels as a cube with
512 on each side, spread over the box around the mesh. Details thinner than about two voxels
are lost. If steps grow or move the model, the grid makes room for it automatically.

To make the grid finer or coarser, press the gear in the top bar and move **Detail** in the
**Grid** tab. A finer grid keeps thinner parts, in the view and in what the window exports,
but each step of the slider takes about four times as much graphics memory, and more time.
The slider ends at the detail for which most models fit on your graphics card. In a browser
it does not, because a browser does not say how much memory there is. This is a setting of
yours and not of the object, because it depends on your computer. Other open windows use it
once you go back to them. `distill export` and `distill measure` always use 512 when they
run without a window.

The bar under the slider shows how much of the graphics card's memory distill uses, how much
other programs use, and how much is free. A warning below it says when hardly any is free.
The bar is not available in a browser.

A spinner in the bottom right corner shows that a change is being computed, or the mesh to
export, and the text under it says what distill is doing. Until it disappears, the view may
still show the previous version of the model.

The voxels are larger than you set if the model's surface would need more graphics memory
than distill lets it have, or if the result extends far past the mesh. A result that is
endless on some side, such as a ground plane, is cut off at the edge of the grid.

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
| A | Add a step or a module |
| F | Frame everything shown |
| Numpad 1, 3, 7 | Front, side and top views |
| M | Show the source mesh in place of the result, or the result again |
| ? | Show or hide the list of controls |

If the model is slow to draw, it looks softer while you move the camera, so that the
movement stays smooth. It is sharp again as soon as you stop.

On a Mac, use ⌘ instead of Ctrl. The mouse moves the camera only when it is over the 3D
view. The single keys (A, F, M, the numpad and ?) also work only there, and only while no
text field is active. To leave a text field, click outside the panel. In the script editor,
Ctrl + Z undoes your typing instead.
