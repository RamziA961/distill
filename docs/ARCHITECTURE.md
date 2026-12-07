# Architecture

distill turns a mesh into a signed distance field (SDF), runs user shader scripts over it in
sequence, and turns the result back into a mesh.

This file holds two views:

- **Current:** what the code does today. Update it in the same change that alters the
  architecture, and add a row to the [change log](#change-log).
- **Target:** what we are aiming for. It is a working hypothesis: change it when observation
  or progress shows a better design, and record why in the change log.

Bug numbers (#1–#8) refer to the codebase analysis doc.

## Current

Bevy 0.17. A Cargo workspace: the `distill` app crate and `crates/distill_core`, which holds
the engine-independent geometry and BVH and is unit tested.

```mermaid
flowchart TD
    obj["assets/models/*.obj"] -->|bevy_obj| mesh["Mesh asset"]

    subgraph core_crate["distill_core (plain Rust)"]
        bvh_build["Bvh::build<br/>median split on the longest centroid axis<br/>leaf size 4, triangles reordered per leaf"]
    end

    subgraph bvh_plugin["BvhPlugin"]
        build["bvh_system<br/>reads mesh triangles<br/>logs and skips unusable meshes"]
    end

    subgraph vox_plugin["VoxelizationPlugin"]
        queue["queue_voxelization<br/>fixed 8192-entry buffers (#5)<br/>one shared job slot (#4)"]
        kernel["voxelizer.compute.wgsl<br/>128³ grid, padded bounds<br/>BVH closest point, 1-ray parity sign (#3, #7)"]
        extract["extract_voxelization_data<br/>staging readback to Image<br/>R32Float 3D, CPU + GPU copies"]
        spawn["spawn_raymarch_render_targets<br/>proxy cuboid, unpadded bounds (#2)"]
        snap["snapshotter<br/>PNG slices to temp/"]
    end

    mesh --> build
    build --> bvh_build
    bvh_build -->|"BvhData component<br/>48-byte nodes and triangles"| queue
    queue -->|"bevy_app_compute one-shot worker"| kernel
    kernel -->|"GPU to CPU readback"| extract
    extract -->|"VoxelizationData component"| spawn
    extract --> snap
    spawn -->|"CPU to GPU re-upload"| frag["raymarcher.frag.wgsl<br/>StandardMaterial extension, PBR lighting"]
    cam["CameraPlugin<br/>fly camera"] -.->|"camera uniform, rewritten every frame"| frag
```

## Target

### Data flow

```mermaid
flowchart LR
    file["Mesh file<br/>OBJ, glTF"] --> tris["Triangles"] --> bvh["BVH"]
    bvh --> vox["Voxelize<br/>closest distance<br/>winding-number sign"]
    vox --> grid["SDF grid<br/>3D texture on GPU<br/>one domain per pipeline"]
    empty["Empty grid<br/>(later)"] -.-> s1
    grid --> s1["Script 1"] --> s2["Script 2"] --> sn["Script n"]
    sn --> mesher["Mesher<br/>surface nets"] --> out["OBJ / STL file"]
    ron["pipeline.ron<br/>steps and parameters"] -.-> s1 & s2 & sn
    s1 & s2 & sn -.->|"any step"| preview["Raymarch preview"]
```

- Each script is a WGSL function the host wraps in a compute pass. It reads one grid and
  writes the next (ping-pong textures). Step outputs are cached, so editing step k reruns
  only steps k to n.
- Grids stay on the GPU. The only readback is the mesher's input (or a snapshot).
- Scripts work in model units, so the same chain runs at preview and export resolution.
- A built-in re-distance step can be inserted where a script needs true distances.
- Saving a script reruns the pipeline from that step (Bevy asset hot reload).

### Crates

```mermaid
flowchart TD
    app["distill (app)<br/>viewer and editor shell"] --> plugin["distill_bevy<br/>pipeline components<br/>render-world step runner<br/>preview material"]
    plugin --> gpu["distill_gpu (wgpu only)<br/>voxelize kernel<br/>script runner, naga validation"]
    plugin --> core
    gpu --> core["distill_core (plain Rust)<br/>triangles, BVH, grid domain<br/>pipeline file, meshing, export"]
```

Only `distill` and `distill_bevy` should need changes on a Bevy upgrade. `distill_core` is
tested on CPU in CI.

## Change log

| Date | Commit | Change |
| --- | --- | --- |
| 2026-12-07 | `57c2a47` | Baseline recorded. Target set: mesh to SDF to script steps to mesh. |
| 2026-12-07 | PR_PLACEHOLDER | Added `distill_core`. The BVH moved there and now splits spatially (#1) and rejects empty meshes (#8). GPU triangles carry positions only. |
