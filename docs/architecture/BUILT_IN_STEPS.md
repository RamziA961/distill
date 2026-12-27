# Built-in steps

Most steps are scripts. A script works out one point at a time, and cannot see how the rest
of the model hangs together. Two steps need to, so they are built in:

- **True distances** makes a field's values real distances again.
- **Remove crumbs** removes small pieces that are not attached to anything.

This page explains how they work. The comments at the top of `true_distances.wesl` and
`remove_crumbs.wesl` list their passes. The [glossary](../GLOSSARY.md) explains terms such
as field, cell and brick.

## What they have in common

A field says how far each point is from the surface. A later step such as Hollow or Offset
relies on that: to grow a model by 2 mm, it moves the surface to where the field says 2 mm.
If the values are wrong, the wall comes out uneven.

Both steps therefore need to answer the same question: how far is this voxel from the
nearest point of a surface? Checking every point of the surface for every voxel would take
far too long. Instead, they work in three stages:

```mermaid
flowchart LR
    find["Find<br/>points on the surface,<br/>brick by brick"] --> spread["Spread<br/>them from corner<br/>to corner"] --> slide["Slide<br/>along the surface to the<br/>point nearest each voxel"]
```

1. **Find.** The surface passes between two neighbouring voxels if one is inside the model
   and the other is outside. Their values show where between them it is. Each brick keeps
   the points nearest the eight corners of its cell.
2. **Spread.** Each corner of the grid's cells asks other corners which point they know, and
   keeps the one nearest to itself. The first rounds ask corners far away, and the later
   rounds ask closer ones. A point can so cross the whole grid in about ten rounds. This is
   known as jump flooding. A corner can miss the very nearest point, but it ends up with one
   close to it.
3. **Slide.** A voxel starts from the points that the corners of its cell know. These are
   near the right place, but not exactly there. From each, it moves along the surface
   towards itself in a few short moves, and keeps the shortest distance it finds.

The result is accurate to a small part of a voxel on smooth surfaces. At sharp edges it can
be off by most of a voxel, because the grid cannot hold a perfectly sharp edge.

## True distances

A step that twists, bends, stretches or displaces a model puts the surface in the right
place, but leaves the values around it wrong. True distances keeps the surface where it is,
and measures every value again with the three stages above.

- **It reads its input only at the surface.** The field before it does not need to hold more
  than that.
- **It never runs by itself.** It takes several times as long as a script and softens sharp
  edges slightly, and only steps that rely on distances need it. The user adds it where it
  helps.
- **It cannot see past the grid.** The grid makes room for the whole shape that is measured,
  but this is not possible for an endless shape, such as a tilted ground plane. In that
  case, distances near the edge of the grid can be too large.

## Remove crumbs

A web, a lattice or a cut can leave small pieces that are not attached to the model, and an
imported mesh can contain stray parts. This step finds the separate pieces, and removes
those that are small next to the largest. A piece goes if it has less than `percent` of the
largest one's volume. That is 1 for a new step, and at 100 only the largest piece stays.

### Finding the pieces

Two voxels belong together if they are both inside the model and share a face. Voxels that
touch only at an edge or a corner do not.

1. **Within each brick,** connected voxels are grouped into *parts*. All bricks do this at
   the same time, without looking at each other. A cell that is entirely inside the model
   has no brick, and is one part.
2. **Across bricks,** parts that touch are joined into *pieces*. Every part has a number and
   holds a link to a part with a lower number, or to itself. To join two parts, the step
   follows the links of each to the end, and links the end with the higher number to the
   other. All parts that are connected then lead to the same end, which stands for the
   piece. This is known as union-find.
3. **The voxels of each piece are added up.** Pieces that are too small are *loose*, and the
   rest are *kept*.

Many joins happen at once on the GPU. That is safe because a link only ever changes to a
lower number, so links cannot form a loop. If two joins change the same link, the one that
comes second notices and joins what the first one put there as well. It also makes long,
thin shapes quick: a coil does not have to be followed from one end to the other.

### Removing them without a trace

It is not enough to mark the voxels of a crumb as outside. The values *around* it still say
how far away the crumb is. A later Offset of 2 mm would find the places where the field says
2 mm, and the crumb would be back.

Near a loose piece, the step therefore writes the distance to the kept surface instead. It
uses the same three stages as True distances, with two differences:

- **It finds and spreads two sets of points,** one for the kept surface and one for the
  loose pieces. Comparing the two shows where a loose piece is close enough to matter.
- **Its slides ignore loose pieces.** The input still contains them, so a slide can wander
  off the model and onto a crumb. A place counts only if the surface is still there when the
  loose voxels are treated as outside. If it is not, the slide goes halfway back and tries
  again from there.

Everywhere else, the values are copied exactly as they were. This has two effects: the step
does not soften edges elsewhere, and the field before it has to hold as much as the next
step reads.

If nothing is loose, the passes for spreading are skipped.

### Limits

- **Distances near a removed crumb can be too large,** by about a voxel at sharp edges and
  rarely by two or three. They are not noticeably too small, which would leave a bump after
  an offset.
- **Very dusty models can keep some dust.** There is room for 16 parts in each brick on
  average. When it runs out, all of a brick is treated as one part, so that nothing large is
  cut apart.
