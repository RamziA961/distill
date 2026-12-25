# Preview

How the 3D view draws, cuts and measures a field, part of the
[architecture](../ARCHITECTURE.md). It shows `SdfData`'s previewed field, the result or a
chosen step's output, by raymarching it straight from the GPU. Nothing is meshed to draw it.

- [Drawing](#drawing)
- [Views and the section](#views-and-the-section)
- [Measuring in the view](#measuring-in-the-view)
- [Drawing only when needed](#drawing-only-when-needed)
- [Code](#code)

## Drawing

The preview draws on a cuboid over the grid, a child of the model's entity, so it moves with
the model and goes with it. The raymarcher draws the cuboid's far faces, so the camera can
go inside, and extends Bevy's `StandardMaterial`, so the model is lit and hides things as a
mesh does.

- **Marching**: each step is as long as the field says is safe, divided by the field's
  steepness. A ray crosses a cell without a brick in one go, as no surface comes within one.
- **Normals** are the gradient of the field smoothed over neighbouring voxels, so the
  surface shades without showing them.
- **The lights** are the app's, a studio of three that shine from directions, not points, so
  a model of any size is lit the same. The main one is well to the side, as light from
  straight ahead hides a groove. They stay where they are, brightest on the front, or follow
  the camera if the user has them. A render brings the same three on its own camera unless
  asked for the scene's, as an agent judges by single pictures from any side.
- **The floor and the background** are the app's, and only the window's: a render draws its
  subject alone, as lines around it would tell an agent nothing. The floor follows the size
  worked out for the key, so it moves once a change has settled.
- **The source mesh** takes the result's place in the window when asked for, as one after
  the other shows a small change that side by side does not. A render still draws the two
  beside each other, from a copy of the mesh only it sees, as an agent gets one picture.
- **The same code reads fields everywhere.** The raymarcher and the GPU passes share
  `sparse.wesl`. It takes its bindings from `distill::sparse_field`, which the app replaces
  with one binding the field in a material's group.

## Views and the section

What the preview shows is set by resources, one setting for every preview, which the toolbar
and the control server both change:

- `PreviewView` picks the view: shaded, thin walls, step count or sign. Each is one function
  in `views.wesl`.
- `ThinWalls` holds the thickness the thin-wall view marks.
- `SectionView` is a plane facing any way that cuts one side of the model away. The
  raymarcher marches only the part of each ray it keeps, and a `SectionPlane` draws the
  field on the cut. The editor's handles on it slide and tilt it.

## Measuring in the view

The ruler, the thickness gauge, and the size and volume in the key work on the CPU, on a
copy of the previewed field. It is read back without waiting whenever the field changes and
the pipeline settles, and kept only while a tool or the section is on. Another thread works
out the size and volume.

## Drawing only when needed

The window is drawn at the display's refresh while a pipeline has not settled, the window
gets events or an image is captured, and for half a second after. Otherwise it is drawn ten
times a second, so an open model does not keep the GPU busy.

GPU memory is taken in small blocks, as a block is given back only once all in it is freed,
and a resize replaces fields of hundreds of MB.

## Code

| Part | Where |
| --- | --- |
| Plugin and shader modules | `crates/distill_bevy/src/preview.rs`, with the WESL in `crates/distill_bevy/src/shaders/` |
| Cuboid and material | `crates/distill_bevy/src/preview/raymarch.rs`, `crates/distill_bevy/src/preview/raymarch_material.rs` |
| Views, section | `crates/distill_bevy/src/preview/view.rs`, `crates/distill_bevy/src/preview/section.rs`, `crates/distill_bevy/src/preview/section_plane.rs` |
| Section's handles | `src/editor/section_gizmo.rs` |
| Measuring tools | `src/editor/measure.rs`, with each tool in `src/editor/measure/` |
| Camera, lights | `src/camera.rs`, `src/lighting.rs` |
| Source mesh | `src/source_view.rs` |
| Floor, background | `src/scene.rs`, with the WESL in `src/scene/` |
| Pace and GPU setup | `src/pace.rs`, `src/gpu.rs` |
