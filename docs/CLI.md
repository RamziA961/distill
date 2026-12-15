# Command line

With no command, `distill` opens its window. With a command, it runs an object's pipeline
without a window and carries the command out, for scripts, batch work and tests.

```sh
distill [FILE]                 # open the window, on FILE if given
distill export FILE DIR …      # write the result as a mesh, and slices if asked for
distill measure FILE …         # measure the result
```

`distill --help` lists the commands, and `distill <command> --help` a command's options.
From a checkout, `mise run run-release` runs an optimized build and passes its arguments
on: `mise run run-release export assets/objects/cow.distill.ron out`.

## Opening the window

`distill [FILE]` opens the window, on `FILE` if given: a `.distill.ron` object, or an OBJ
mesh to import as an object with no steps.

## Without a window

Every command takes the object first and works the same way until its own job:

1. It opens `FILE`, a `.distill.ron` object, or an OBJ mesh as an object with no steps.
2. It waits for the pipeline to run, for up to `--timeout` seconds.
3. If a step that is on does not compile or did not run, it names the step on stderr and
   exits with 1, doing nothing more. Steps are counted from 1 there, as in the pipeline
   window.
4. It carries out its job and exits with 0.

| Option | Default | |
| --- | --- | --- |
| `--timeout SECONDS` | 300 | How long the pipeline may take before the command gives up. |

The commands need a GPU, as the window does. Only what a command answers goes to stdout;
errors and the log go to stderr, warnings and errors only unless `RUST_LOG` asks for more.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Done. |
| 1 | The file could not be opened, a step did not compile or run, the pipeline ran past `--timeout`, or the job failed. Stderr says which. |
| 2 | The arguments are wrong. Stderr says how, with the usage. |

## `distill export FILE DIR`

Writes the result into `DIR`, made if missing: the mesh as OBJ and STL, and a PNG for each
layer of the grid if `--slices` asks for them.

| Option | Default | |
| --- | --- | --- |
| `--name NAME` | The file's name without its extension, such as `cow` | What to name the files, without an extension or a folder. |
| `--slices KIND` | None | Also write slices showing `KIND`, one of the four below. |

| Slice kind | Shows | Files |
| --- | --- | --- |
| `occupancy` | White outside the surface, black inside. | `cow_occ_000.png`, … |
| `signed_distance` | Blue inside, red outside, green near the surface. | `cow_sd_000.png`, … |
| `absolute_distance` | The distance to the surface, from black near it to white far away. | `cow_ad_000.png`, … |
| `maximum_surface_projection` | One image looking down the grid, brightest where the surface is. | `cow_msp_000.png` |

It prints each mesh file written, then the slices' folder if it wrote slices, one a line:

```sh
$ distill export assets/objects/cow.distill.ron out --slices occupancy
out/cow.obj
out/cow.stl
out
```

The files are written beside `DIR` and moved into it once all of them are, so an export
that fails partway leaves nothing in `DIR`. Files already there with the same names are
replaced.

## `distill measure FILE`

Measures the result, as the control server's `distill/measure` and the MCP `measure` tool
do, and prints the answer as one line of JSON. All sizes are in model units, the mesh's
own. Each flag asks one thing; all but `--volume` and `--step` can be given again, and are
answered in the order given.

| Option | Answers |
| --- | --- |
| `--volume` | The solid's volume, in cubic model units. |
| `--point X,Y,Z` | The distance to the surface at the point, negative inside. |
| `--ray ORIGIN DIRECTION` | Every place the ray crosses the surface, nearest first, each with the surface's normal there. Both are `X,Y,Z`; the direction need not be of unit length. |
| `--extent REGION` | The box around the solid within the region. |
| `--step N` | Measures the model as step `N`, counted from 0, leaves it, rather than the pipeline's result. |

A region is `all`, or a range on any of the axes, separated by commas, with either end
left open:

| Region | Is |
| --- | --- |
| `all` | Everywhere. |
| `y=0.12..` | Everything above y = 0.12. |
| `x=-1..1,z=..0` | Between x = -1 and 1, and below z = 0. |

```sh
$ distill measure assets/objects/cow.distill.ron --volume --extent y=0.5.. --ray 0,10,0 0,-1,0
{"extents":[{"min":[-3.94,0.5,-1.49],"max":[6.04,2.77,1.49],"size":[9.98,2.27,2.99]}],"rays":[[{"point":[0.0,1.75,0.0],"distance":8.25,"entering":true,"normal":[0.01,1.0,0.0]},{"point":[0.0,-1.82,0.0],"distance":11.82,"entering":false,"normal":[0.2,-0.98,0.0]}]],"distances":[],"volume":56.92,"voxel_size":0.02}
```

(Numbers shortened here.) The answer holds:

| Field | Holds |
| --- | --- |
| `extents` | Per `--extent`, the box around the solid in it, as `min`, `max` and `size`; `null` where it holds no solid. |
| `rays` | Per `--ray`, its crossings. Each has its `point`, its `distance` from the origin, whether the ray is `entering` the solid there or leaving it, and the surface's `normal`, a unit vector out of the solid. They alternate between entering and leaving, so the distances between them are the thicknesses of walls and the widths of gaps. |
| `distances` | Per `--point`, the distance to the surface. Outside the grid it is the value at the grid's edge, so less than the true distance. |
| `volume` | With `--volume`, the volume. Left out otherwise. |
| `voxel_size` | A voxel's side on the grid it was measured on. Places on the surface are found to within about one. |

A ray in along the reverse of a crossing's normal crosses the wall there square on, the
shortest way: the way to measure a wall's thickness.
