# Preview

This page explains how the 3D view draws, cuts and measures a field. It is part of the
[architecture](../ARCHITECTURE.md). The view shows the previewed field in `SdfData`, which
is either the result or the output of a chosen step. It raymarches the field directly on the
GPU, without making a mesh first.

- [Drawing](#drawing)
- [Views and the section](#views-and-the-section)
- [Measuring in the view](#measuring-in-the-view)
- [Drawing only when needed](#drawing-only-when-needed)
- [Where to start in the code](#where-to-start-in-the-code)

## Drawing

The preview is a box that covers the grid, in which the
[`raymarcher`](https://ramzia961.github.io/distill/docs/distill_bevy/shaders/raymarcher/index.html)
follows a ray through the field for each pixel. The box is a child of the model's entity, so
it moves with the model and is removed with it. Its material extends Bevy's
`StandardMaterial`, so the model is lit like a mesh and hides what is behind it.

The raymarcher and the GPU passes read fields with the same code, `sparse.wesl`. The app
only replaces the module that says where the field is bound.

What is around the model belongs to the app, and differs between the window and a render,
which is a picture made for an agent:

- **The lights** are a studio setup of three. In the window, they stay in place or follow
  the camera, as the user chooses. A render puts them on its own camera unless the scene's
  lights are requested, because an agent judges the model from single pictures taken from
  any side.
- **The floor and the background** appear only in the window. Lines around the model would
  tell an agent nothing.
- **The source mesh** replaces the result in the window when the user asks for it. Switching
  between the two reveals small changes that are hard to see side by side. A render does
  draw them side by side, because an agent gets a single picture.

## Views and the section

Resources control what the preview shows. Each applies to every preview, and both the
toolbar and the control server can change it:

- `PreviewView` selects the view: shaded, thin walls, step count or sign. `ThinWalls` says
  which walls count as thin.
- `SectionView` is a plane that cuts away one side of the model. The raymarcher only cuts.
  The field on the cut is drawn by a separate `SectionPlane`.

## Measuring in the view

The ruler, the thickness gauge, and the size and volume in the key are computed on the CPU,
from a copy of the previewed field. The copy is read back without waiting for the GPU
whenever the field has changed and the pipeline settles. It is kept only while a tool or the
section is on. The size and volume are computed on another thread.

## Drawing only when needed

The window is drawn at the display's refresh rate while a pipeline has not settled, while
the window receives events, while an image is being captured, and for half a second after
that. The rest of the time it is drawn ten times a second, so that an open model does not
keep the GPU busy.

## Where to start in the code

Each file starts with a comment that explains it.

| To change | Start at |
| --- | --- |
| How the model is drawn | `crates/distill_bevy/src/preview.rs`, with the shaders in `crates/distill_bevy/src/shaders/` |
| Views and the section | `crates/distill_bevy/src/preview/view.rs`, `crates/distill_bevy/src/preview/section.rs` |
| Measuring tools | `src/ui/editor/measure.rs` |
| Camera, lights, floor and source mesh | `src/view/` |
| How often the window is drawn | `src/pace.rs` |
