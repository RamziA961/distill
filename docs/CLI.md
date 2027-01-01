# Command line

Most commands tell distill what to do and open the window. The two that do a job and report
the result, `export` and `measure`, can also run without a window if you add `--headless`.
This is useful for scripts, batch work and tests. `mesh check` never opens one.

```sh
distill                        # open the window with nothing loaded
distill new                    # start an object with no mesh
distill open FILE              # open an object or a mesh
distill export FILE DIR …      # open it and write the result as a mesh, and slices if asked for
distill measure FILE …         # open it and measure the result
distill mesh check FILE        # find what is wrong with a mesh, such as holes
distill mcp                    # let an agent use the app, as an MCP server
distill call METHOD [PARAMS]   # call an open window from a script
```

[Driving distill from outside](DRIVING.md) explains `mcp` and `call`.

`distill --help` lists the commands, `distill <command> --help` lists a command's options,
and `distill --version` prints the version. In a checkout, `mise run run-release` runs an
optimized build and passes its arguments on:
`mise run run-release export assets/objects/cow.distill out --headless`.

`FILE` is either a `.distill` object or an OBJ, STL or glTF mesh. A mesh is imported as an
object with no steps.

## `distill new`

Starts an object with no mesh, to which steps add shapes. Nothing is written to disk until
you save it.

| Option | Default | |
| --- | --- | --- |
| `--size SIZE` | 2 | The side of the work box, in model units. Choose a size close to the model's. |

## Doing a job

`export` and `measure` both work as follows:

1. They open `FILE`.
2. They wait up to `--timeout` seconds for the pipeline to run.
3. If an enabled step did not compile or run, they name the step on stderr and stop. In
   these messages steps are counted from 1, as in the pipeline panel.
4. They write or measure the result.

| Option | Default | |
| --- | --- | --- |
| `--headless` | Off | Does not open a window, and exits when the job is done. |
| `--timeout SECONDS` | 300 | How long to wait for the pipeline before giving up. |

Without `--headless`, the window stays open afterwards so that you can look at the result,
and the command ends when you close it. Errors are shown in the window too. If there is no
display to open a window on, the command reports this and exits with code 1.

Both commands need a GPU, with or without a window. Only the job's result goes to stdout.
Errors and the log go to stderr. With `--headless`, the log contains only warnings and
errors, unless `RUST_LOG` asks for more.

### Exit codes

With `--headless`:

| Code | Meaning |
| --- | --- |
| 0 | The job is done. |
| 1 | The file could not be opened, a step did not compile or run, the pipeline took longer than `--timeout`, or the job failed. The message on stderr says which. |
| 2 | The arguments are wrong. The message on stderr says how, and shows the usage. |

## `distill export FILE DIR`

Writes the result into `DIR` as a mesh, and creates the folder if it does not exist. With
`--slices`, it also writes a zip with one PNG for each layer of the grid.

| Option | Default | |
| --- | --- | --- |
| `--name NAME` | The name of `FILE` without its extension, such as `cow` | The name for the exported files, without an extension or a folder. |
| `--format FORMAT` | `stl` | The mesh format, `stl`, `obj` or `gltf`, which writes a `.glb`. |
| `--sharp-edges` | Off | Keeps the mesh's edges sharp, which are otherwise rounded off by about half a voxel. It takes longer, and does not work for imported meshes or with built-in steps. [Exporting](USING.md#exporting) explains why. |
| `--slices KIND` | None | Also writes slices of one of the four kinds below. They go in a zip such as `cow_occ.zip`, or in a single PNG for the kind that is one image. |
| `--unzipped` | Off | Writes each slice as a separate file in `DIR` instead of in a zip. |

| Slice kind | Shows | Images |
| --- | --- | --- |
| `occupancy` | White outside the surface, black inside. | `cow_occ_000.png`, … |
| `signed_distance` | Blue inside, red outside, green near the surface. | `cow_sd_000.png`, … |
| `absolute_distance` | The distance to the surface, from black near it to white far away. | `cow_ad_000.png`, … |
| `maximum_surface_projection` | One image looking down the grid, brightest where the surface is. | `cow_msp.png` |

The command prints the path of each file it writes, one per line. For unzipped slices, it
prints `DIR` instead:

```sh
$ distill export assets/objects/cow.distill out --slices occupancy --headless
out/cow.stl
out/cow_occ.zip
```

The files are first written next to `DIR`, and are moved into it once all of them are
complete. If an export fails partway, it leaves nothing in `DIR`. Existing files with the
same names are replaced.

If a mesh does not enclose a solid everywhere, a warning on stderr says why. It is written
all the same. [`distill mesh check`](#distill-mesh-check-file) explains the problems.

## `distill measure FILE`

Measures the result and prints the answer as one line of JSON. It gives the same
measurements as the control server's `distill/measure` and the MCP `measure` tool. All sizes
are in model units, which are the mesh's own.

Each option below requests one measurement, except `--step`, which chooses what to measure.
You need to request at least one measurement. You can repeat `--point`, `--ray` and
`--extent`, and the answers come back in the order you gave them.

| Option | Answers |
| --- | --- |
| `--shape` | The overall shape of the solid: how many pieces it has, what it rests on, and its size at several heights from bottom to top. |
| `--volume` | The volume of the solid, in cubic model units. |
| `--point X,Y,Z` | The distance from the point to the surface, negative inside. |
| `--ray ORIGIN DIRECTION` | Every place where the ray crosses the surface, nearest first, with the surface's normal at each. Both arguments are `X,Y,Z`. The direction does not need to have unit length. |
| `--extent REGION` | The box around the part of the solid that is within the region. |
| `--step N` | Measures the output of step `N`, counted from 0, instead of the pipeline's result. |

A region is either `all`, or a range on one or more axes, separated by commas. Either end of
a range can be left open:

| Region | Covers |
| --- | --- |
| `all` | Everywhere. |
| `y=0.12..` | Everything above y = 0.12. |
| `x=-1..1,z=..0` | Everything between x = -1 and 1 and below z = 0. |

```sh
$ distill measure assets/objects/cow.distill --headless --volume --extent y=0.5.. --ray 0,10,0 0,-1,0
{"extents":[{"min":[-3.94,0.5,-1.49],"max":[6.04,2.77,1.49],"size":[9.98,2.27,2.99]}],"rays":[[{"point":[0.0,1.75,0.0],"distance":8.25,"entering":true,"normal":[0.01,1.0,0.0]},{"point":[0.0,-1.82,0.0],"distance":11.82,"entering":false,"normal":[0.2,-0.98,0.0]}]],"distances":[],"volume":56.92,"voxel_size":0.02}
```

The numbers here are shortened. The answer has these fields:

| Field | Holds |
| --- | --- |
| `extents` | For each `--extent`, the box around the solid in that region, as `min`, `max` and `size`. It is `null` if the region contains no solid. |
| `rays` | For each `--ray`, a list of crossings. Each crossing has its `point`, its `distance` from the origin, whether the ray is `entering` or leaving the solid, and the surface's `normal`, a unit vector that points out of the solid. Crossings alternate between entering and leaving, so the distances between them give the thickness of walls and the width of gaps. |
| `distances` | For each `--point`, the distance to the surface. For a point outside the grid, this is the value at the grid's edge, which is less than the true distance. |
| `volume` | The volume. Present only with `--volume`. |
| `shape` | The overall shape of the solid, with y pointing up: `piece_count`, the largest `pieces`, the `space_count` and largest `spaces` closed up inside with no way out, the `center_of_mass` of the largest piece and the `base` it rests on, and `levels`, which are cuts from bottom to top. Present only with `--shape`. |
| `voxel_size` | The side of a voxel on the grid that was measured. Positions on the surface are accurate to about one voxel. |

To measure the thickness of a wall, take a crossing's normal, reverse it, and send a ray
into the wall in that direction. This ray crosses the wall at a right angle, which is the
shortest way through.

## `distill mesh check FILE`

Finds what is wrong with an OBJ, STL or glTF mesh, and prints the answer as one line of
JSON. The mesh can come from any program. The command needs neither a window nor a GPU.

```sh
$ distill mesh check out/cow.stl
{"solid":true,"triangles":2391900,"parts":1,"open_edges":0,"crowded_edges":0,"turned_edges":0,"crossings":0,"folds":0,"slivers":259}
```

The answer has these fields:

| Field | Holds |
| --- | --- |
| `solid` | Whether it is clear everywhere what is inside the solid. This is so if `open_edges`, `crowded_edges`, `turned_edges` and `crossings` are all 0. |
| `triangles` | How many triangles the mesh has. |
| `parts` | How many separate parts the mesh has. Several are not a problem in themselves. |
| `open_edges` | Edges with only one triangle, which are those around holes. |
| `crowded_edges` | Edges with more than two triangles. |
| `turned_edges` | Edges between two triangles of which one faces inwards. |
| `crossings` | Pairs of triangles that cut through each other. CAD programs can refuse a mesh that has any. A cut that goes exactly through the corners of triangles can be missed. |
| `folds` | Places where the surface goes back over itself, like paper with a crease. Most are too small to see. A CAD program may refuse them. |
| `slivers` | Triangles that are at least 100 times as long as they are high. They are harmless in most programs. |

Corners in the same place count as one, whatever the format says. The exit code is 0 even if
there are problems. It is 1 if the file cannot be read, and the message on stderr says why.
