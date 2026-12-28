# Preview

This page explains how the 3D view draws, cuts and measures a field. It is part of the
[architecture](../ARCHITECTURE.md). The view shows the previewed field in `SdfData`, which
is either the result or the output of a chosen step. It raymarches the field directly on the
GPU, without making a mesh first.

- [Drawing](#drawing)
- [Views and the section](#views-and-the-section)
- [Measuring in the view](#measuring-in-the-view)
- [Drawing only when needed](#drawing-only-when-needed)
- [Code](#code)

## Drawing

The preview is drawn on a cuboid that covers the grid. The cuboid is a child of the model's
entity, so it moves with the model and is removed with it. The raymarcher draws the far
faces of the cuboid, so the camera can go inside it. It extends Bevy's `StandardMaterial`,
so the model is lit like a mesh and hides what is behind it.

- **Marching**: each step along a ray is as long as the field says is safe, divided by the
  field's steepness. A ray crosses a cell without a brick in one step, because there is no
  surface in such a cell.
- **Normals** are the gradient of the field, smoothed over neighbouring voxels so that the
  individual voxels are not visible in the shading.
- **The lights** belong to the app. They are a studio setup of three lights that shine from
  directions instead of points, so models of any size are lit the same. The main light is
  well to the side, because light from straight ahead hides grooves. The lights either stay
  in place, brightest on the front of the model, or follow the camera if the user turns that
  on. A render puts the same three lights on its own camera unless the scene's lights are
  requested, because an agent judges the model from single pictures taken from any side.
- **The floor and the background** also belong to the app, and appear only in the window. A
  render draws only its subject, because lines around it would tell an agent nothing. The
  floor uses the size that is computed for the key, so it moves once a change has settled.
- **The source mesh** replaces the result in the window when the user asks for it. Switching
  between the two reveals small changes that are hard to see side by side. A render does
  draw the two side by side, because an agent gets a single picture. It uses a copy of the
  mesh that only the render can see.
- **The same code reads fields everywhere.** The raymarcher and the GPU passes share
  `sparse.wesl`. It gets its bindings from `distill::sparse_field`, and the app replaces
  that module with one that binds the field in a material's group.

## Views and the section

Resources control what the preview shows. Each setting applies to every preview, and both
the toolbar and the control server can change it:

- `PreviewView` selects the view: shaded, thin walls, step count or sign. Each view is one
  function in `views.wesl`.
- `ThinWalls` holds the thickness below which the thin-wall view marks a wall.
- `SectionView` is a plane, facing in any direction, that cuts away one side of the model.
  The raymarcher marches only the part of each ray on the side that is kept, and a
  `SectionPlane` draws the field on the cut. The editor's handles on the plane slide and
  tilt it.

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

GPU memory is allocated in small blocks. A block is released only when everything in it has
been freed, and a resize replaces fields of hundreds of MB.

## Code

| Part | Where |
| --- | --- |
| Plugin and shader modules | `crates/distill_bevy/src/preview.rs`, with the WESL in `crates/distill_bevy/src/shaders/` |
| Cuboid and material | `crates/distill_bevy/src/preview/raymarch.rs`, `crates/distill_bevy/src/preview/raymarch_material.rs` |
| Views, section | `crates/distill_bevy/src/preview/view.rs`, `crates/distill_bevy/src/preview/section.rs`, `crates/distill_bevy/src/preview/section_plane.rs` |
| Section's handles | `src/ui/editor/section_gizmo.rs` |
| Measuring tools | `src/ui/editor/measure.rs`, with each tool in `src/ui/editor/measure/` |
| Camera, lights | `src/view/camera.rs`, `src/view/lighting.rs` |
| Source mesh | `src/view/source_view.rs` |
| Floor, background | `src/view/scene.rs`, with the WESL in `src/view/scene/` |
| Pace and GPU setup | `src/pace.rs`, `src/gpu.rs` |
