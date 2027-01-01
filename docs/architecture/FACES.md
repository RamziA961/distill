# Flat and round faces

This page explains how the flat and round faces of a model are found. It is part of the
[architecture](../ARCHITECTURE.md).

A CAD program needs to know that a hole is a cylinder, and not thousands of triangles.
`distill_solid` finds the planes, cylinders, cones, spheres and tori that a model is made
of. [Solids](SOLIDS.md) are built from them. The app does not use it yet.

```mermaid
flowchart LR
    mesh["Exact mesh"] --> samples["Samples<br/>one for each triangle"]
    samples --> search["Search<br/>fit a surface and let it grow"]
    search --> tidy["Tidy<br/>join parts, share axes"]
    tidy -->|"look again around<br/>the axes found"| search
    tidy --> faces["Faces, and the places<br/>that are none"]
```

- [Finding a face](#finding-a-face)
- [Refusing what is not a face](#refusing-what-is-not-a-face)

## Finding a face

- **Faces are found from the distance alone.** The steps could say which shapes they add,
  but then every script would have to, and a step that bends the model would make it wrong.
  A script does not need to do anything for its faces to be found.
- **Points are moved onto the surface first.** The exact mesh only says roughly where they
  are and which are next to each other. The distance then places them to within a few
  ten-thousandths of a voxel, which is what lets a cylinder be told from something nearly
  round.
- **The simplest surface wins.** A torus can be fitted to nearly any small patch. A less
  simple surface is only chosen if it fits clearly more of the model. In the same way, a
  radius of 6.0000002 becomes 6 if that fits as well.
- **Large faces help small ones.** A narrow bevel says little about its own axis, so the
  axes of larger faces are tried on it.
- **Faces meet by growing towards each other.** The mesh is a little rough at the edges, so
  a triangle there says little about its face. Each face keeps only the triangles that are
  clearly its own, and grows from those until it meets the others. Rounding can also make
  the mesh cut off an edge by a few thousandths of a voxel, which looks like a tiny bevel.
  That has no triangle of its own, so the faces beside it take it over.
- **A face needs enough voxels.** The round corner of a box is found if its radius is about
  four voxels or more. Smaller ones are usually reported as not recognised, and a higher
  resolution helps.

## Refusing what is not a face

CAD programs build on these faces, so a wrong one is worse than a missing one.

- **A face has to end somewhere.** Every narrow strip of a free shape, such as a soft seam,
  is close to some cylinder. A true face ends at an edge, or where the model suddenly bends
  in another way. Where it just goes on, there is no face, and the place is reported as not
  recognised. The limit between the two was measured on a few parts, so a strip could still
  pass for a face. Each face therefore says how far off it is.
- **Nothing is given to a face only because it is left over.** A triangle across an edge
  lies on neither face exactly. It goes to one of them only if it is close to both, or lies
  exactly on one. Anything else that is left is reported, even a bump of a few triangles in
  the middle of a flat side.
- **A place says why it has no face**, because each reason needs another change to the
  model. A strip narrower than a voxel needs a higher resolution. A soft seam goes on
  smoothly into the faces beside it, and can become a round fillet. Anything else, such as
  an oval hole or a gear tooth, is a free shape. This is measured along the border of the
  place.
- **Small bits that are close to each other are one place.** The mesh can break a tiny bevel
  into a hundred bits. A list of those would hide everything else.
