# Modelling for a 3D printer

For a model that the user has said is to be printed. Use what they say of their printer and
material. Where they say nothing, choose, and say what you assumed, rather than ask.

## How it stands

- **A print lies as it is modelled**, with its lowest y on the printer's bed. Model
  something that prints lying down but is used upright, such as a plaque, lying down from
  the start, its front facing up, and render it from above.
- **Give it a flat base** wide enough to stand on: a round underside touches the bed at a
  point.
- **What hangs over needs supports** in most printers, and those inside a closed model
  cannot be taken out. How far a slope can lean without any depends on the printer: resin
  allows more than filament. Nylon powder holds up what is printed in it, so needs none.

## Sizes

**Set the size** with `set_size` when the user says how large the print is to be, such as 80
mm tall, or the export comes out at the wrong size. Do it once the shape is there, as it is
worked out from the result, and again after a step that makes the model larger. `measure`
then gives this `size`.

A length in model units grows with the size. **Give one that must stay the same in its own
unit**, such as a wall of 2 mm: `set_value` with `"value": 2, "unit": "mm"`, or `@unit(mm)`
before a parameter of your own. Leave sizes and positions that belong to the design in model
units, or parts drift apart when the size changes. Set the size first: without one, a model
unit is taken for a millimetre. If such a length changes the outside of the model, `measure`
afterwards, and set the size again if it is off.

Export an STL for printing, and a glTF for a game or other 3D software: it keeps the size
everywhere. An OBJ cannot say its unit. The answer to an export has `about_size`, which says
what happened to the size. Pass it on to the user.

**The standard mesh suits most prints.** It rounds edges off by about half a voxel, which a
print hardly shows. Export with `sharp_edges` for parts that must fit together exactly. It
does not work for an imported mesh or with built-in steps, as those only exist as voxels. A
mesh with sharp edges nearly always has some `crossings`, tiny places where triangles cut
through each other, so the answer says that it is not `solid`. Tell the user that a slicer
may have to repair it, and that the standard mesh is there if it cannot.

How thin a wall can be, how wide a hole must be and how much room parts need between them
depend on the printer and the material. Take them from the user where they give them.
Otherwise choose, keep each as a parameter, and say what you chose. A wall also needs about
four voxels to hold together.

`view` with `mode: thin_walls` and `thin_wall` set to the thinnest wall marks thinner ones
red.

**Parts that fit together**: take the gap off one of the two, not both, and add any texture
where they do not meet. Measure across the opening once every step is in. Say what gap you
chose and which value changes it, as the first print often shows that it needs to.

## Hollow prints

Resin and powder are left inside a closed hollow, so it needs holes; filament needs none.
`measure` with `shape: true` gives a `space_count` of 0 once every space has a way out.

- **Make at least two**: one to empty it and one to let air in. They go after the hollow,
  through the wall and into every space inside.
- **A hole in a flat base is closed off by the bed** while it prints, and in resin the
  closed space pulls at the bed like a suction cup. Put a second hole through a side, low
  down, or cut a channel across the base from the hole to its edge.
- **Hide them** underneath, at the back or where another part covers them.
- **Check that they are open** with a ray through each, which should meet nothing until the
  far wall, and look for spaces they do not reach with a section.

## A lattice inside

The ready-made `lattice` is in distill://skill/recipes/containers. Which `fill` suits:

| Printer | What matters inside | Fills that suit |
| --- | --- | --- |
| Filament | Steep walls print well; thin rods and long level spans do not | Honeycomb standing upright, gyroid |
| Resin | Resin must run out; level parts need supports | Rods, gyroid |
| Powder, nylon | Powder must come out; nothing needs supports | Octet, rods, grid, gyroid |
| Powder, metal | Powder must come out; level parts need supports | Rods, gyroid |

- If the printer is not known, the default, rods, suits most.
- **A slicer can fill a filament print by itself**, so model a lattice for one only if it
  must show, or be where it is put.
- **Holes**: between rods of any kind is one space. A gyroid parts the inside in two, and
  each needs its own. Each tube of a honeycomb is closed off, so use that only where the
  tubes' ends are cut open.
- The spaces, about `cell` less `thickness`, must be wide enough for what has to come out.
- A hole can meet a rod. Move the hole, or the lattice with its `x`, `y` and `z`.
