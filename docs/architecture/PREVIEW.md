# Preview

This page explains how the 3D view draws, cuts and measures a field. It is part of the
[architecture](../ARCHITECTURE.md). The view shows the previewed field in `SdfData`, which
is either the result or the output of a chosen step. It raymarches the field directly on the
GPU, without making a mesh first.

- [Drawing](#drawing)
- [Modes](#modes)
- [Views and the section](#views-and-the-section)
- [Measuring in the view](#measuring-in-the-view)
- [Drawing only when needed](#drawing-only-when-needed)

## Drawing

The preview is a box that covers the grid, in which the
[`raymarcher`](https://ramzia961.github.io/distill/docs/distill_bevy/shaders/raymarcher/index.html)
follows a ray through the field for each pixel. The box is a child of the model's entity, so
it moves with the model and is removed with it. Its material extends Bevy's
`StandardMaterial`, so the model is lit like a mesh and hides what is behind it.

What is around the model belongs to the app, and differs between the window and a render,
which is a picture made for an agent:

- **The lights** are a studio setup of three. In the window, they stay in place or follow
  the camera, as the user chooses. A render puts them on its own camera unless the scene's
  lights are requested, because an agent judges the model from single pictures taken from
  any side.
- **The floor and the background** appear only in the window. Lines around the model would
  tell an agent nothing.

## Modes

The window shows one of four things in the same place: the field, the mesh that an export
would write, the solid that CAD programs need, or the mesh that the object was made from.
Switching between them reveals small differences that are hard to see side by side. A render
does draw the result and the source mesh side by side, because an agent gets a single
picture.

Each is a mode with tools of its own, because a tool for a field, such as the section, means
nothing for triangles. `Mode` says which one is on. The toolbar only has the tools of that
mode, and whatever works on the field in the view stops in the other modes. While a mesh or
solid is being made, a plain copy of the field stands in for it, without the section or
another view, because their controls are not there. The preview itself stays as it is, as an
agent can ask for a picture of it at any time. If there is nothing to show in the end, the
view stays empty, so that nobody takes the field for what an export writes. That is also so
if a step is broken, because the model is then not what the steps make.

Both meshes are drawn in the same way, so that their triangles can be compared. Each
triangle has one shade, and the light is always at the camera. The shader of the mesh also
draws the edges, so that they can fade out where they would cover the surface. A render
lights the source mesh like the result instead, because it is for comparing their shapes.

The mode for the exported mesh shows what an export would write, and what is wrong with it,
before anyone finds out in another program. The mesh is made by the same code as an exported
file, in the background, when the mode is entered and whenever the result changes in it.
Leaving the mode cancels this. Nothing is marked until the user asks for a kind of problem.
Each problem then has a ring that stays large enough to see from far away, because most are
smaller than a pixel.

The mode for the solid shows whether the model can become a
[solid with true faces](SOLIDS.md), or what is in the way and what usually helps. A thin
dark line shows where one face ends and the next begins. It follows the edges that were
calculated for the solid, or the triangles if no solid could be built. Places without a face
are tinted, so that their shape can still be seen, and all problems have a ring from the
start, because they are what someone came to see. It is the same view as for the exported
mesh, as both show what an export could write: the work in the background, the list, the
rings and the way to go from one to the next are shared. Only developer builds have this
mode, because a solid cannot be exported yet.

The face under the pointer is highlighted, and a click selects it. The corner of the view
then says what it is, with the size that a drawing would give, such as the diameter of a
hole. That size comes from the surface that was found, so it is as exact as the face. Only
an area is measured on the triangles. Faces can be selected even if there is no solid yet,
because those that were found are already right.

## Views and the section

Resources control what the preview shows. Each applies to every preview, and both the
toolbar and the control server can change it:

- `PreviewView` selects the view: shaded, thin walls, step count or sign. `ThinWalls` says
  which walls count as thin. Each view has a shader of its own, because some GPUs are much
  slower with a shader that also contains the other views. The shader is compiled when the
  view is first shown, so a picture for an agent waits until it is ready.
- `SectionView` is a plane that cuts away one side of the model. The raymarcher only cuts.
  The field on the cut is drawn by a separate `SectionPlane`.

## Measuring in the view

The ruler, the thickness gauge, and the size and volume in the key are computed on the CPU,
from a copy of the previewed field. The copy is read back without waiting for the GPU
whenever the field has changed and the pipeline settles. It is kept only while a tool or the
section is on. The size and volume are computed on another thread.

## Drawing only when needed

The window is drawn at the display's refresh rate only while something changes. The rest of
the time it is drawn a few times a second, so that an open model does not keep the GPU busy.

The closer the camera, the more pixels the model covers, and each has a ray to follow. The
app measures how long the GPU takes to draw the view. If this is too long, the view is drawn
with fewer pixels while the camera moves, and stretched to its full size. The editor is
drawn afterwards, so it always stays sharp, and renders are never drawn this way.
