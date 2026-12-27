//! Tests the voxelizer against the CPU reference in distill_core.

use std::{f32::consts::PI, time::Duration};

use distill_core::{
    Aabb, BRICK, Bvh, Field, SdfGrid, SparseField, Triangle, sparse::BAND_VOXELS, surface_nets,
};
use distill_gpu::{
    Band, PassTimer, SdfFormatError, SparseSdf, Voxelizer, check_sdf_format, read_sparse,
};
use glam::{Quat, UVec3, Vec3};

use super::{adapter, device, gpu, voxels};

/// The most that storing a value as a half float can change it, as a fraction of the value.
const HALF_FLOAT: f32 = 1.0 / 2048.0;

fn voxelize(device: &wgpu::Device, queue: &wgpu::Queue, bvh: &Bvh, grid: &SdfGrid) -> Vec<f32> {
    voxelize_counting(device, queue, bvh, grid).0
}

/// The voxelized field's value at every voxel, and how many bricks the field took.
fn voxelize_counting(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bvh: &Bvh,
    grid: &SdfGrid,
) -> (Vec<f32>, u32) {
    let voxelizer = Voxelizer::new(device).unwrap_or_else(|e| panic!("{e}"));
    let (field, bricks) = voxelizer
        .voxelize(device, queue, bvh, grid, Band::SURFACE)
        .unwrap_or_else(|e| panic!("{e}"));
    let read = read_sparse(device, queue, &field).unwrap();
    let field = Field::sparse(&read);
    (voxels(grid).map(|v| field.at(v)).collect(), bricks)
}

/// Checks a voxelized `value` against `expected`, the exact signed distance. Within the band
/// around the surface, bricks hold the field, and the two must be the same. Past the band, the
/// value must be on the same side, no closer than the band, and right to within a cell.
fn assert_voxel(grid: &SdfGrid, index: glam::UVec3, value: f32, expected: f32) {
    let band = BAND_VOXELS * grid.voxel_size;
    if expected.abs() <= band {
        assert!(
            (value - expected).abs() <= 1e-5 * (1.0 + expected.abs()) + HALF_FLOAT * expected.abs(),
            "voxel {index}: GPU {value}, CPU {expected}"
        );
    } else {
        let cell = BRICK as f32 * grid.voxel_size;
        assert!(
            (value < 0.0) == (expected < 0.0)
                && value.abs() >= band * (1.0 - HALF_FLOAT)
                && (value - expected).abs() <= cell,
            "voxel {index}, past the band: GPU {value}, CPU {expected}"
        );
    }
}

/// A cube turned by `rotation`. Its faces are wound counterclockwise as seen from outside.
pub(super) fn cube(center: Vec3, half: f32, rotation: Quat) -> Vec<Triangle> {
    let corner = |i: u32| {
        center
            + rotation
                * (half
                    * Vec3::new(
                        if i & 1 == 0 { -1.0 } else { 1.0 },
                        if i & 2 == 0 { -1.0 } else { 1.0 },
                        if i & 4 == 0 { -1.0 } else { 1.0 },
                    ))
    };
    let faces = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    faces
        .iter()
        .flat_map(|&[a, b, c, d]| {
            [
                Triangle::new(corner(a), corner(b), corner(c)),
                Triangle::new(corner(a), corner(c), corner(d)),
            ]
        })
        .collect()
}

/// A UV sphere with `segments` segments around it, and `rings` rings from pole to pole.
pub(super) fn uv_sphere(radius: f32, segments: u32, rings: u32) -> Vec<Triangle> {
    open_uv_sphere(radius, segments, rings, 0)
}

/// The same as [`uv_sphere`], but without the first `open_rings` rings around +y, which leaves a
/// hole.
fn open_uv_sphere(radius: f32, segments: u32, rings: u32, open_rings: u32) -> Vec<Triangle> {
    let point = |ring: u32, segment: u32| {
        let (theta, phi) = (
            PI * ring as f32 / rings as f32,
            2.0 * PI * segment as f32 / segments as f32,
        );
        radius
            * Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            )
    };
    let mut triangles = Vec::new();
    for ring in open_rings..rings {
        for segment in 0..segments {
            // The last segment ends exactly at the first one's points.
            let next = (segment + 1) % segments;
            let (a, b) = (point(ring, segment), point(ring, next));
            let (c, d) = (point(ring + 1, next), point(ring + 1, segment));
            if ring > 0 {
                triangles.push(Triangle::new(a, b, d));
            }
            if ring < rings - 1 {
                triangles.push(Triangle::new(b, c, d));
            }
        }
    }
    triangles
}

#[test]
fn cube_matches_the_cpu_reference() {
    let (device, queue) = gpu();
    let (center, half) = (Vec3::new(0.5, -2.0, 1.0), 0.75);
    // When the cube is aligned with the axes, rays along the grid used to pass exactly through
    // its edges, and crossings were counted wrongly. The winding number does not use rays.
    for rotation in [
        Quat::IDENTITY,
        Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
    ] {
        let bvh = Bvh::build(&cube(center, half, rotation), 4).unwrap();
        // This is not a multiple of the workgroup size, and rows of this length need padding
        // when they are read back.
        let grid = SdfGrid::fit(&bvh.bounds(), 37, 4).unwrap();
        let values = voxelize(&device, &queue, &bvh, &grid);

        for index in voxels(&grid) {
            let p = grid.voxel_center(index);
            let local = rotation.inverse() * (p - center);
            let inside = (local.abs() - half).max_element() < 0.0;
            let distance = bvh.closest_distance(p);
            let expected = if inside { -distance } else { distance };
            let value = values[grid.linear_index(index)];
            if distance > 1e-3 {
                assert_voxel(&grid, index, value, expected);
            }
        }
    }
}

/// The layers of the coarse grid and the bricks can be recorded in parts, with each part of the
/// bricks in its own submission. The result must be exactly the same as with a single pass over
/// each.
#[test]
fn parts_fill_the_grid_as_one_pass_each_does() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let bvh = Bvh::build(&cube(Vec3::ZERO, 0.75, tilt), 4).unwrap();
    let grid = SdfGrid::fit(&bvh.bounds(), 37, 4).unwrap();
    let whole = voxelize(&device, &queue, &bvh, &grid);

    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut voxelization = voxelizer.prepare(&device, &bvh, &grid, Band::SURFACE, None);
    let mut encoder = device.create_command_encoder(&Default::default());
    let (corner_layers, _) = voxelization.coarse_layers();
    for layer in 0..corner_layers {
        voxelizer.record_coarse(&device, &mut encoder, &voxelization, layer..layer + 1, None);
    }
    let count = voxelizer.record_choose(&mut encoder, &voxelization);
    queue.submit([encoder.finish()]);
    count.start();
    let count = count.wait(&device).unwrap();
    let chosen = count;
    let count = chosen.count();
    assert_eq!(chosen.held, 0, "no field holds any");
    assert!(count > 4, "{count} bricks");
    voxelizer
        .give_pool(&device, &mut voxelization, chosen)
        .unwrap();
    let mut first = 0;
    for size in [1, 3, 2].into_iter().cycle() {
        if first >= count {
            break;
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        voxelizer.record_bricks(
            &device,
            &mut encoder,
            &voxelization,
            first..first + size,
            None,
        );
        queue.submit([encoder.finish()]);
        first += size;
    }
    let read = read_sparse(&device, &queue, &voxelization.into_field()).unwrap();
    let field = Field::sparse(&read);
    let slabs: Vec<f32> = voxels(&grid).map(|v| field.at(v)).collect();
    assert!(whole == slabs, "the slabs differ from one pass");
}

/// Cells far from a mesh get no bricks, so a small cube in a large grid needs only a few.
#[test]
fn bricks_are_sampled_only_near_the_surface() {
    let (device, queue) = gpu();
    let bvh = Bvh::build(&cube(Vec3::ZERO, 0.25, Quat::IDENTITY), 4).unwrap();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 128, 4).unwrap();
    let (values, bricks) = voxelize_counting(&device, &queue, &bvh, &grid);
    let cells = ((grid.resolution + BRICK - 1) / BRICK).element_product();
    assert!(bricks > 0 && bricks * 10 < cells, "{bricks} of {cells}");
    for index in voxels(&grid) {
        let p = grid.voxel_center(index);
        let inside = (p.abs() - 0.25).max_element() < 0.0;
        let distance = bvh.closest_distance(p);
        let expected = if inside { -distance } else { distance };
        if distance > 1e-3 {
            assert_voxel(&grid, index, values[grid.linear_index(index)], expected);
        }
    }
}

/// The voxelizer decides from a cell's corners alone whether it gets a brick. The CPU sees every
/// voxel, so it needs the fewest bricks. The voxelizer should not need many more, for two
/// reasons: it splits the cell's window and judges each part from the nearest corners, and for a
/// closed mesh it has no seam to rule out.
#[test]
fn a_closed_mesh_takes_about_the_bricks_the_cpu_gives_it() {
    let (device, queue) = gpu();
    let bvh = Bvh::build(&cube(Vec3::ZERO, 0.6, Quat::from_rotation_y(0.3)), 4).unwrap();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 128, 4).unwrap();
    let (values, bricks) = voxelize_counting(&device, &queue, &bvh, &grid);
    let cpu = SparseField::from_dense(&Field::new(grid, &values).unwrap()).brick_count();
    assert!(
        f64::from(bricks) < 1.3 * cpu as f64,
        "{bricks} bricks, against {cpu} from the CPU"
    );
}

/// A timed slab only gives an answer once the GPU has run it. The answer is how long it took.
#[test]
fn a_timed_slab_says_how_long_it_took() {
    let (device, queue) = gpu();
    let Some(timer) = PassTimer::new(&device, &queue) else {
        eprintln!("This adapter cannot write timestamps.");
        return;
    };
    let bvh = Bvh::build(&cube(Vec3::ZERO, 0.75, Quat::IDENTITY), 4).unwrap();
    let grid = SdfGrid::fit(&bvh.bounds(), 64, 4).unwrap();
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut voxelization = voxelizer.prepare(&device, &bvh, &grid, Band::SURFACE, None);
    let mut encoder = device.create_command_encoder(&Default::default());
    voxelizer.record_coarse(&device, &mut encoder, &voxelization, 0..u32::MAX, None);
    let count = voxelizer.record_choose(&mut encoder, &voxelization);
    queue.submit([encoder.finish()]);
    count.start();
    let count = count.wait(&device).unwrap();
    voxelizer
        .give_pool(&device, &mut voxelization, count)
        .unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    voxelizer.record_bricks(
        &device,
        &mut encoder,
        &voxelization,
        0..count.fresh,
        Some(&timer),
    );
    queue.submit([encoder.finish()]);
    timer.start_reading();
    assert!(timer.took().is_none(), "answered before the GPU was polled");
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let took = timer.took().expect("the GPU has run it").unwrap();
    assert!(
        took > Duration::ZERO && took < Duration::from_secs(5),
        "took {took:?}"
    );
    assert_eq!(timer.took().unwrap().unwrap(), took, "asked again");
}

/// Two cubes far apart along x fill a long, flat grid. Every voxel still matches the CPU
/// reference. This shows that the GPU uses the grid's three sides and its storage order
/// correctly.
#[test]
fn a_box_grid_matches_the_cpu_reference() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let mut triangles = cube(Vec3::new(-3.0, 0.2, 0.0), 0.5, tilt);
    triangles.extend(cube(Vec3::new(3.0, -0.2, 0.1), 0.4, Quat::IDENTITY));
    let bvh = Bvh::build(&triangles, 4).unwrap();
    let grid = SdfGrid::fit(&bvh.bounds(), 37, 4).unwrap();
    let n = grid.resolution;
    assert!(n.x > 2 * n.y && n.y != n.z, "the grid is {n}");
    let values = voxelize(&device, &queue, &bvh, &grid);

    for index in voxels(&grid) {
        let p = grid.voxel_center(index);
        let distance = bvh.closest_distance(p);
        let expected = if bvh.winding_number(p).abs() > 0.5 {
            -distance
        } else {
            distance
        };
        if distance > 1e-3 {
            assert_voxel(&grid, index, values[grid.linear_index(index)], expected);
        }
    }
}

#[test]
fn a_hole_keeps_the_sign() {
    let (device, queue) = gpu();
    // The cap within 3 of 32 rings from the pole is missing, which leaves a hole about 0.55
    // across. Counting crossings along a ray gave the wrong sign to every voxel whose ray left
    // through the hole.
    let bvh = Bvh::build(&open_uv_sphere(1.0, 64, 32, 3), 4).unwrap();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 40, 4).unwrap();
    let values = voxelize(&device, &queue, &bvh, &grid);

    for index in voxels(&grid) {
        let p = grid.voxel_center(index);
        let value = values[grid.linear_index(index)];
        // The CPU reference decides in the same way. Skip voxels where the winding number is
        // close to 0.5, as rounding may put them on either side.
        let w = bvh.winding_number(p);
        if (w.abs() - 0.5).abs() > 0.05 {
            assert_eq!(value < 0.0, w.abs() > 0.5, "voxel {index} at {p}: w = {w}");
        }
        // Away from the hole and the surface, points inside the sphere must be inside.
        let r = p.length();
        if p.y < 0.5 && (r - 1.0).abs() > 2.0 * grid.voxel_size {
            assert_eq!(value < 0.0, r < 1.0, "voxel {index} at {p}");
        }
    }
}

/// Across a wide hole, the seam in the winding number lies far from every triangle, where only a
/// cell's corners decide whether it gets a brick. Every voxel must still have the sign that the
/// winding number gives it. Cells away from the hole and the surface must still get no brick.
#[test]
fn a_wide_hole_keeps_the_sign_in_far_cells() {
    let (device, queue) = gpu();
    // The cap within 8 of 32 rings from the pole is missing, which leaves a hole about 1.4
    // across. Its seam is further from the mesh than a cell's corners reach.
    let bvh = Bvh::build(&open_uv_sphere(1.0, 64, 32, 8), 4).unwrap();
    assert!(bvh.boundary_length() > 4.0);
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-2.0), Vec3::splat(2.0)), 128, 4).unwrap();
    let (values, bricks) = voxelize_counting(&device, &queue, &bvh, &grid);
    // The rim is long and there are only a few cells, so the bound on the winding number keeps
    // many of them, but not all.
    let cells = ((grid.resolution + BRICK - 1) / BRICK).element_product();
    assert!(bricks * 3 < cells * 2, "{bricks} of {cells}");
    for index in voxels(&grid) {
        let p = grid.voxel_center(index);
        let w = bvh.winding_number(p);
        if (w.abs() - 0.5).abs() > 0.05 {
            let value = values[grid.linear_index(index)];
            assert_eq!(value < 0.0, w.abs() > 0.5, "voxel {index} at {p}: w = {w}");
        }
    }
}

#[test]
fn large_sphere_round_trips() {
    let (device, queue) = gpu();
    let radius = 1.0;
    // This is more triangles than the old buffers held, which had a fixed size of 8,192 entries.
    let triangles = uv_sphere(radius, 160, 81);
    assert!(triangles.len() > 8192);
    let bvh = Bvh::build(&triangles, 4).unwrap();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-radius), Vec3::splat(radius)), 48, 4).unwrap();
    let values = voxelize(&device, &queue, &bvh, &grid);

    let wrong_signs = voxels(&grid)
        .filter(|&index| {
            let distance = grid.voxel_center(index).length() - radius;
            let value = values[grid.linear_index(index)];
            distance.abs() > grid.voxel_size && (value < 0.0) != (distance < 0.0)
        })
        .count();

    let mesh = surface_nets(&Field::new(grid, &values).unwrap());
    assert!(!mesh.is_empty());
    let stray = mesh
        .positions
        .iter()
        .filter(|p| (p.length() - radius).abs() >= grid.voxel_size)
        .count();

    assert_eq!(wrong_signs, 0, "voxels with the wrong sign");
    assert_eq!(stray, 0, "vertices more than a voxel off the sphere");

    let volume = mesh.signed_volume();
    let expected = 4.0 / 3.0 * PI * radius.powi(3);
    assert!(
        (volume - expected).abs() / expected < 0.02,
        "volume {volume}, expected {expected}"
    );
}

#[test]
fn the_sdf_format_needs_its_feature() {
    let adapter = adapter();
    let (with, _) = device(&adapter, distill_gpu::SDF_FEATURE);
    assert_eq!(check_sdf_format(&adapter, &with), Ok(()));
    let (without, _) = device(&adapter, wgpu::Features::empty());
    assert_eq!(
        check_sdf_format(&adapter, &without),
        Err(SdfFormatError::MissingFeature)
    );
}

/// At its surface, where bricks hold it exactly, the voxelized field is as steep as a distance.
/// The preview relies on this when it marches the voxelized mesh. Past the band, the field is
/// interpolated from the corners of its cells, and the steepness measure leaves that out. A
/// tilted cube is used because interpolation is least accurate around sharp edges and corners.
#[test]
fn the_voxelized_field_is_about_as_steep_as_a_distance() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    for (triangles, resolution) in [
        (cube(Vec3::ZERO, 0.5, tilt), 96),
        (uv_sphere(1.0, 64, 32), 96),
    ] {
        let bvh = Bvh::build(&triangles, 4).unwrap();
        let grid = SdfGrid::fit(&bvh.bounds(), resolution, 16).unwrap();
        let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
        let (field, _) = voxelizer
            .voxelize(&device, &queue, &bvh, &grid, Band::SURFACE)
            .unwrap_or_else(|e| panic!("{e}"));
        let check = distill_gpu::SteepnessCheck::new(&device).unwrap_or_else(|e| panic!("{e}"));
        let mut encoder = device.create_command_encoder(&Default::default());
        let probe = check.record(&device, &mut encoder, &[&field]).unwrap();
        queue.submit([encoder.finish()]);
        probe.start();
        let steepness = probe.wait(&device).unwrap()[0];
        assert!(steepness <= 1.05, "steepness {steepness}");
    }
}

/// A voxelized field that is read back has as many bricks as the voxelizer counted, and only
/// some of its cells have one.
#[test]
fn a_field_read_back_holds_the_bricks_counted() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let bvh = Bvh::build(&cube(Vec3::ZERO, 0.5, tilt), 4).unwrap();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 45, 4).unwrap();
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let (field, bricks) = voxelizer
        .voxelize(&device, &queue, &bvh, &grid, Band::SURFACE)
        .unwrap_or_else(|e| panic!("{e}"));
    let sparse = read_sparse(&device, &queue, &field).unwrap();
    assert_eq!(sparse.brick_count(), bricks as usize);
    assert!(bricks > 0 && (bricks as usize) < sparse.cell_count());
}

/// A field needs up to eight bytes for each corner of its cells. A grid for which this fits the
/// GPU's largest storage binding is accepted, and a grid with one more cell along each axis is
/// not.
#[test]
fn a_field_fits_only_a_grid_the_gpu_binds() {
    let (device, _) = gpu();
    let grid = |side: u32| SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 1.0,
        resolution: UVec3::splat(side),
    };
    assert!(SparseSdf::fits(&device, &grid(512)));
    let limits = device.limits();
    let most = limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size);
    // The number of corners along each axis for which a cube of eight-byte values is just over
    // the limit.
    let corners = ((most / 8) as f64).cbrt().ceil() as u32 + 1;
    assert!(!SparseSdf::fits(&device, &grid((corners - 1) * 8)));
}

/// If a mesh is voxelized again on a larger grid and with a deeper band, the bricks that its
/// last field holds are copied, and only the rest are sampled. The result is the same as if
/// everything were sampled again.
#[test]
fn bricks_held_before_are_copied_not_sampled() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let bvh = Bvh::build(&cube(Vec3::ZERO, 0.75, tilt), 4).unwrap();
    // This is not a whole number of cells, so the last cells are partial.
    let grid = SdfGrid::fit(&bvh.bounds(), 91, 4).unwrap();
    assert_ne!(grid.resolution.x % BRICK, 0);
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let voxelize = |grid: &SdfGrid, band, held| {
        voxelizer
            .voxelize_from(&device, &queue, &bvh, grid, band, held)
            .unwrap_or_else(|e| panic!("{e}"))
    };
    let deep = Band {
        inside: Band::SURFACE.inside,
        outside: Band::SURFACE.outside + 12.0,
    };
    let grown = grid.grown(Vec3::new(0.3, 0.0, 0.1), Vec3::new(0.0, 0.5, 0.0));
    let (held, first) = voxelize(&grid, Band::SURFACE, None);
    assert_eq!(first.held, 0);
    for (what, grid, band) in [
        ("the same", &grid, Band::SURFACE),
        ("a larger grid", &grown, Band::SURFACE),
        ("a deeper band", &grid, deep),
        ("both", &grown, deep),
    ] {
        let (anew, sampled) = voxelize(grid, band, None);
        let (copied, chosen) = voxelize(grid, band, Some(&held));
        assert_eq!(chosen.count(), sampled.fresh, "{what}");
        // This is all of them, except those at the old grid's far faces, which repeat its last
        // voxels past the edge.
        assert!(
            chosen.held * 10 >= first.fresh * 9,
            "{what}: {chosen:?} of {first:?}"
        );
        let read = |field| read_sparse(&device, &queue, field).unwrap();
        let (anew, copied) = (read(&anew), read(&copied));
        let (anew, copied) = (Field::sparse(&anew), Field::sparse(&copied));
        for voxel in voxels(grid) {
            let (a, b) = (anew.at(voxel), copied.at(voxel));
            assert!(
                (a - b).abs() <= 0.01 * grid.voxel_size,
                "{what}: {b} copied at {voxel}, {a} sampled"
            );
        }
    }
    // If the voxels lie elsewhere or have another size, nothing can be reused.
    let coarser = SdfGrid::fit(&bvh.bounds(), 80, 4).unwrap();
    assert_eq!(voxelize(&coarser, Band::SURFACE, Some(&held)).1.held, 0);
}
