# Command line

A command says what to do. Each opens the window; the two that do a job and answer, `export`
and `measure`, do without it given `--headless`, for scripts, batch work and tests.

```sh
distill                        # open the window, on nothing
distill new                    # start an object with no mesh
distill open FILE              # open an object or a mesh
distill export FILE DIR …      # open it and write the result as a mesh, and slices if asked for
distill measure FILE …         # open it and measure the result
```

`distill --help` lists the commands, `distill <command> --help` a command's options, and
`distill --version` prints the version. From a checkout, `mise run run-release` runs an
optimized build and passes its arguments on:
`mise run run-release export assets/objects/cow.distill.ron out --headless`.

A `FILE` is a `.distill.ron` object, or an OBJ, STL or glTF mesh to import as an object with
no steps.

## `distill new`

Starts an object with no mesh, whose steps add its shapes. Nothing is written until it is
saved.

| Option | Default | |
| --- | --- | --- |
| `--size SIZE` | 2 | The side of its work box, in model units: about the model's size is best. |

## Doing a job

`export` and `measure` work the same way until their own part:

1. They open `FILE`.
2. They wait for the pipeline to run, for up to `--timeout` seconds.
3. If a step that is on does not compile or did not run, they name the step on stderr and do
   nothing more. Steps are counted from 1 there, as in the pipeline window.
4. They write or measure the result.

| Option | Default | |
| --- | --- | --- |
| `--headless` | Off | Opens no window, and exits once done. |
| `--timeout SECONDS` | 300 | How long the pipeline may take before the job is given up. |

Without `--headless` the window stays open on the object afterwards, to look at the result,
and the command ends when it is closed. What goes wrong shows in the window too. With no
display to open one on, the command says so and exits with 1.

Both need a GPU, with a window or without. Only what a job answers goes to stdout; errors
and the log go to stderr. With `--headless` the log holds warnings and errors only, unless
`RUST_LOG` asks for more.

### Exit codes

With `--headless`:

| Code | Meaning |
| --- | --- |
| 0 | Done. |
| 1 | The file could not be opened, a step did not compile or run, the pipeline ran past `--timeout`, or the job failed. Stderr says which. |
| 2 | The arguments are wrong. Stderr says how, with the usage. |

## `distill export FILE DIR`

Writes the result into `DIR`, made if missing: the mesh as OBJ and STL, or one of them, and
a PNG for each layer of the grid, together in a zip, if `--slices` asks for them.

| Option | Default | |
| --- | --- | --- |
| `--name NAME` | The file's name without its extension, such as `cow` | What to name the files, without an extension or a folder. |
| `--format FORMAT` | Both | Write the mesh as `obj` or `stl` alone. |
| `--slices KIND` | None | Also write slices showing `KIND`, one of the four below: `cow_occ.zip`, or a PNG for the kind that is one image. |
| `--unzipped` | Off | Write each slice as a file of its own in `DIR`, rather than in a zip. |

| Slice kind | Shows | Images |
| --- | --- | --- |
| `occupancy` | White outside the surface, black inside. | `cow_occ_000.png`, … |
| `signed_distance` | Blue inside, red outside, green near the surface. | `cow_sd_000.png`, … |
| `absolute_distance` | The distance to the surface, from black near it to white far away. | `cow_ad_000.png`, … |
| `maximum_surface_projection` | One image looking down the grid, brightest where the surface is. | `cow_msp.png` |

It prints each file written, one a line, or `DIR` for unzipped slices:

```sh
$ distill export assets/objects/cow.distill.ron out --slices occupancy --headless
out/cow.obj
out/cow.stl
out/cow_occ.zip
```

The files are written beside `DIR` and moved into it once all of them are, so an export that
fails partway leaves nothing in `DIR`. Files already there with the same names are replaced.

## `distill measure FILE`

Measures the result, as the control server's `distill/measure` and the MCP `measure` tool
do, and prints the answer as one line of JSON. All sizes are in model units, the mesh's own.
Each flag asks one thing, and at least one other than `--step` must be given; all but
`--shape`, `--volume` and `--step` can be given again, and are answered in the order given.

| Option | Answers |
| --- | --- |
| `--shape` | What the solid is like as a whole: how many pieces it is in, what it rests on, and its size at heights from bottom to top. |
| `--volume` | The solid's volume, in cubic model units. |
| `--point X,Y,Z` | The distance to the surface at the point, negative inside. |
| `--ray ORIGIN DIRECTION` | Every place the ray crosses the surface, nearest first, each with the surface's normal there. Both are `X,Y,Z`; the direction need not be of unit length. |
| `--extent REGION` | The box around the solid within the region. |
| `--step N` | Measures the model as step `N`, counted from 0, leaves it, rather than the pipeline's result. |

A region is `all`, or a range on any of the axes, separated by commas, with either end left
open:

| Region | Is |
| --- | --- |
| `all` | Everywhere. |
| `y=0.12..` | Everything above y = 0.12. |
| `x=-1..1,z=..0` | Between x = -1 and 1, and below z = 0. |

```sh
$ distill measure assets/objects/cow.distill.ron --headless --volume --extent y=0.5.. --ray 0,10,0 0,-1,0
{"extents":[{"min":[-3.94,0.5,-1.49],"max":[6.04,2.77,1.49],"size":[9.98,2.27,2.99]}],"rays":[[{"point":[0.0,1.75,0.0],"distance":8.25,"entering":true,"normal":[0.01,1.0,0.0]},{"point":[0.0,-1.82,0.0],"distance":11.82,"entering":false,"normal":[0.2,-0.98,0.0]}]],"distances":[],"volume":56.92,"voxel_size":0.02}
```

(Numbers shortened here.) The answer holds:

| Field | Holds |
| --- | --- |
| `extents` | Per `--extent`, the box around the solid in it, as `min`, `max` and `size`; `null` where it holds no solid. |
| `rays` | Per `--ray`, its crossings. Each has its `point`, its `distance` from the origin, whether the ray is `entering` the solid there or leaving it, and the surface's `normal`, a unit vector out of the solid. They alternate between entering and leaving, so the distances between them are the thicknesses of walls and the widths of gaps. |
| `distances` | Per `--point`, the distance to the surface. Outside the grid it is the value at the grid's edge, so less than the true distance. |
| `volume` | With `--volume`, the volume. Left out otherwise. |
| `shape` | With `--shape`, the solid as a whole, y up: `piece_count`, the largest `pieces`, the largest one's `center_of_mass` and the `base` it rests on, and `levels`, cuts from bottom to top. Left out otherwise. |
| `voxel_size` | A voxel's side on the grid it was measured on. Places on the surface are found to within about one. |

A ray in along the reverse of a crossing's normal crosses the wall there square on, the
shortest way: the way to measure a wall's thickness.
