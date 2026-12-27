# Recipes: containers

Sizes are given relative to the model, since every model differs. Adapt the steps rather
than copying them.

## Closed hollow with an opening

For anything that must stand, be hollow, and have a way in.

1. **flat base** - cut the bottom off a little above the lowest point (a few percent of the
   model's height), so the base is a usable flat face.
2. **hollow** - a wall whose thickness comes from what the user asked, else a few percent of
   the smallest dimension, and never under about four voxels. Running after the base cut
   gives the base a floor.
3. **slot** (or **opening**) - cut a shape away through the wall. Measure where the surface
   is there, and make the shape taller than the wall is thick so it cuts right through.
4. Any second opening is another cut like it, deeper than the wall it goes through and not
   so deep that it reaches the far one.

Check with sections on two axes through the slot: the wall should be even and the slot
should open into the cavity.

## Light but stiff inside

**lattice** - the ready-made step leaves an outer wall and fills the rest, so it goes where
the hollow would, not after one. Use it where a plain hollow is too weak, or for its looks
where the model is cut open.

- **Which `fill`**: Rods are diagonal and light. A Grid is lighter still, but leans over
  when pushed aslant. An Octet is the strongest, and the heaviest of the three. A Gyroid is
  one curved wall, and a Honeycomb is tubes, very stiff along them. If it is to be printed,
  the printer decides: see distill://skill/modelling/printing.
- **Where it falls**: rods cross at `x`, `y`, `z`, which start in the middle of the model,
  and every `cell` from there; those of Rods and an Octet cross halfway between too. Choose
  `cell` to go a whole number of times into the inside, for rods to meet the walls rather
  than run just beside them.
- **How much it weighs**: rods twice as thick take four times the material, and a `cell`
  twice as wide takes a quarter. For a Gyroid or a Honeycomb it is twice, and half. Measure
  the volume before and after, and compare a fill or two.
- Make `thickness` four voxels or more. A section shows whether it holds together.
- A step after it that moves the surface moves the lattice too: see *Textured surface* in
  distill://skill/recipes/reshaping.
- In a script of your own, `distill::lattice` fills any shape, or makes one with no wall, as
  a lamp or a vent might be.

## Open web

**voronoi web** - the ready-made `voronoi_web` keeps round strands along the surface, with
irregular holes between them and nothing behind. It hollows by itself, so it goes where the
hollow would.

- **What stays closed**: narrow parts and sharp edges, where there is no room for a hole. So
  a cut face gets a solid rim, and a leg or an ear stays whole. If too much of the model is
  closed, make `cell` smaller.
- **How strong it is**: strands a sixth to a quarter of `cell` wide. Make them four voxels
  or more.
- **Loose bits** can be left where narrow parts meet the web. Add a built-in `remove_crumbs`
  after the web, then count the pieces with `measure`. If a larger part has come off, raise
  its `percent`, or change `cell` or `thickness` a little to keep the part.
- **Before a step that thickens or textures it**, add a built-in `true_distances`. Growing
  the surface makes strands thicker on both sides, so holes soon close.
- **A solid part**, such as a base to stand on: add a shape there after the web, or in the
  script take the smaller of the web and what is to stay solid.
- **An open top** is cut after the web, and then has no rim. For a rim, add a ring there.

## Vase, bowl or cup

1. **flat base** - as above. Cut before hollowing, so the base gets a floor.
2. **hollow** - as above.
3. **open top** - cut away everything above a height. This cut comes after hollowing so it
   opens the cavity; cut before, and the cut face would get a wall and close the top. If the
   top stays closed, check with a side section that the cut is below the cavity's ceiling.

The two cuts run on either side of the hollowing on purpose: a cut before it gets a wall, a
cut after it opens the cavity.

To make a vase from a shape rather than a model, start with `new` and a first step that adds
a cone or a capsule.
