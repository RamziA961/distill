# Exact meshes

This page explains how an export makes a mesh with sharp edges. It is part of the
[architecture](../ARCHITECTURE.md).

The usual mesh is made from the result's voxels, which rounds off every edge by about half a
voxel. An export can also keep them sharp, by asking the scripts themselves for the distance
at any point, which makes an exact mesh. The usual mesh stays the default, because it is
quicker, works for every object, and hardly ever has triangles that cut through each other.

```mermaid
flowchart LR
    field["Field<br/>on the grid"] --> cells["Cells that the<br/>surface passes through"]
    cells --> place["Place the vertices"]
    place --> mesh["Exact mesh"]
    steps["The steps<br/>on the GPU"] <-->|"distances at<br/>any point"| place
```

- [Asking the steps for a distance](#asking-the-steps-for-a-distance)
- [Placing the vertices](#placing-the-vertices)
- [Time](#time)

## Asking the steps for a distance

- **The steps run at the points that are asked for.** On a grid, a step looks up what the
  step before it stored, and what lies between two voxels is interpolated. For an exact
  mesh, the steps run one after another at the very points where the distance is needed, so
  nothing is lost between voxels.
- **A step can call the steps before it.** Many scripts also read their input beside the
  point, for example to see which way the surface faces. Such a step first writes down all
  the points that it needs. The steps before it run there, and then it runs again with the
  answers. Edges from before a blur or a web therefore stay as exact as any others.
- **Each script is compiled once, by itself.** Putting all steps into one shader would be
  simpler. But the GPU's driver copies a function to every place that calls it, so a few
  steps that read several points each would take minutes to compile.
- **Scripts and the library are the same in both cases.** Only the small module that reads a
  script's input is replaced. A new library function therefore works in an exact mesh
  without further work.
- **Imported meshes and built-in steps are refused.** They only exist on a grid, so there is
  nothing to ask for the distance between its voxels. The error names the step.

## Placing the vertices

- **The grid still finds the surface.** It says which cells the surface passes through, and
  only the vertices are placed exactly. This is quick, but a detail too small for the grid
  is missing from the exact mesh too.
- **Placing the vertices is ordinary code on the CPU.** All it needs is a way to ask for
  distances, and it asks for many at once, so that the GPU does the heavy part. It can be
  tested without a GPU, on shapes whose distance is known from a formula.
- **Parts that nearly touch keep their own vertices.** The mesh has a vertex between every
  eight neighbouring voxels that the surface passes through. Two separate pieces of the
  surface can pass between the same eight. Each then gets its own vertex, in the usual mesh
  too. If they shared one, triangles would stretch across the gap as spikes.
- **Every edge has two triangles.** Slicers and CAD programs need this to tell what is
  inside. In rare places four would meet at one, and the mesh then joins or parts the solid
  there, even if the model says otherwise. So a rod or the tip of a rim that is only about a
  voxel thick can still break into specks. Only where the box cuts a model off is the mesh
  open.
- **The model says where a thin rim goes on.** Where solid corners of the grid lie across
  from each other, the grid cannot tell whether the solid goes on between them. The usual
  mesh leaves a gap, because separate parts must not grow together. In a thin rim, that
  makes a tiny tunnel. An exact mesh asks for the distance halfway instead. Well-known ways
  to guess it from the corners, such as the asymptotic decider, were right only half of the
  time near sharp edges.
- **Exact vertices matter more than perfect triangles.** Along a sharp edge, several
  vertices lie in one line, and a few of the thin triangles between them fold back on their
  neighbours, or cut through others nearby. A CAD program can refuse a mesh with triangles
  that cut through each other. Choosing how each quad is cut avoids most of these, but
  nearly every exact mesh has some left, and the export then warns about them. Moving the
  vertices would avoid more, but would take them off the surface.

## Time

- **Exactness costs time, and there is no limit.** The points multiply from step to step. A
  single blur is no problem, but the steps before three blurs in a row run about 36,000
  times for each distance. An export is something to wait for, so the user decides how long.
  They can cancel it in the Export panel, and an agent can cancel an export that it has
  started. Closing distill stops it too.
- **It works on another thread, from its own copy of the scripts.** The window stays usable.
  The GPU gets as many points at a time as it can do in about 10 ms, because the whole
  desktop waits for each batch.
- **A browser has only one thread, which also draws the page.** The page goes on drawing
  while the GPU works. Work on the mesh itself pauses often to let it draw, but a few parts
  do not, so a large mesh can hold the page up for a moment. Chromium takes about 2 ms to
  say that the GPU is done, however little it did. Scripts that ask for many points in turn,
  like two blurs in a row, therefore take several times as long as on a desktop.
