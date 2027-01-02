# Solids and STEP files

This page explains how the [faces](FACES.md) of a model become a solid that CAD programs can
open. It is part of the [architecture](../ARCHITECTURE.md).

A solid is made of faces that end at edges, which end at corners, without any gap between
them. STEP is the standard file for that. `distill_solid` builds the solid, compares it with
the model, and writes the file. The app shows [what is in the way](PREVIEW.md#modes) of a
solid, and does not write the file yet.

```mermaid
flowchart LR
    faces["Faces"] --> build["Build<br/>edges and corners"]
    build --> check["Check<br/>compare with the model"]
    check --> step["STEP file"]
    build -->|"do not fit together"| problem["What is wrong,<br/>and where"]
    check -->|"not the same"| problem
```

- [Edges and corners](#edges-and-corners)
- [Comparing it with the model](#comparing-it-with-the-model)
- [Writing the file](#writing-the-file)

## Edges and corners

- **The mesh only says what is next to what.** Each edge and corner is calculated from the
  faces that meet there. They are therefore as exact as the faces, at any resolution.
- **Faces that touch need more care than faces that cross.** A fillet goes on smoothly into
  the side beside it, and the two surfaces hardly say where one ends. The edge is where both
  face the same way. Where several such edges meet, they are found first, and the corner
  from them.
- **Two bores of the same size cross in a point.** Four faces meet there, but a mesh has no
  vertex at that point, so it connects two of them. Such points are found from the surfaces,
  and the faces are cut apart there. The sizes may differ by a rounding error, because
  people write 0.866 for half the root of three.
- **A whole ball or ring is cut in two.** It has no edge of its own, and a face has to end
  somewhere.

## Comparing it with the model

CAD programs accept a solid that is closed, also if it is not the right one. A groove that
is narrower than a voxel can be missing from both the mesh and the faces.

- **The model is asked, and not the mesh.** The distance is asked at points all over the
  faces and along the edges, four in the length of a voxel. Each has to be zero, to within a
  hundredth of a voxel, and the model has to be on the right side.
- **The rest of the space is searched too.** A slit inside a block, or a thin plate beside
  it, touches no face, and the mesh can miss it. So the whole space is searched for a
  surface that belongs to no face. The distance says how far away the nearest one is, so
  most of the space is done in a few large steps. It says nothing about what is behind that
  one, so near the faces the steps are as small as the smallest detail. A place close to a
  surface where the model gives no distance is a reason to refuse.
- **The edges of a face may not cross.** Each can be right by itself and run a little past
  the one that cuts it off. CAD programs do not accept such a face, so this is looked for
  first.
- **It relies on distances that are not too large.** A step that bends the model can make
  them so, and then something thin could still be missed. Distances that are too small only
  take longer.
- **It says how closely it looked.** A detail can be missed if it is narrower than a quarter
  of a voxel, which is the space between the points and the size of the smallest steps. The
  result has that size in it, and a solid with a shorter edge is refused.
- **Only a checked solid can be written.** Nothing can change a solid between these stages,
  and the writer does not take any other.

## Writing the file

- **Everything is written, or nothing.** If a single place is not recognised or does not
  fit, there is no file, but a list of places that are in the way. It can be incomplete,
  because each stage needs the one before: corners are not looked for until every face is
  known. A file with a part missing would look right until someone made it.
- **What is in the way comes with what usually helps.** Both are made from the same few
  kinds of problems, so the app can also count them, or show where they are.
- **The writer is our own.** It needs about thirty kinds of entries. The libraries that
  write STEP files bring a whole CAD kernel, which is large, above all for the website.
