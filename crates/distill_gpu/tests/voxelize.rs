//! Runs the voxelizer on a GPU and checks it against the CPU reference in distill_core.
//!
//! Without a GPU these tests print a note and pass, unless DISTILL_REQUIRE_GPU is set (as in
//! CI, which uses Mesa's software Vulkan driver).

use std::f32::consts::PI;

use distill_core::{Aabb, Bvh, SdfGrid, Triangle, surface_nets};
use distill_gpu::{Voxelizer, read_sdf, sdf_texture_descriptor};
use glam::{Quat, UVec3, Vec3};

fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = futures_lite::future::block_on(
        instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
    );
    let adapter = match adapter {
        Ok(adapter) => adapter,
        Err(error) if std::env::var_os("DISTILL_REQUIRE_GPU").is_none() => {
            eprintln!("No GPU adapter ({error}); skipping.");
            return None;
        }
        Err(error) => panic!("DISTILL_REQUIRE_GPU is set but there is no adapter: {error}"),
    };
    eprintln!("Using {:?}", adapter.get_info());
    let device =
        futures_lite::future::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("the adapter gives a device with default limits");
    Some(device)
}

fn voxelize(device: &wgpu::Device, queue: &wgpu::Queue, bvh: &Bvh, grid: &SdfGrid) -> Vec<f32> {
    let voxelizer = Voxelizer::new(device).unwrap_or_else(|e| panic!("{e}"));
    let texture = device.create_texture(&sdf_texture_descriptor(grid));
    let view = texture.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    voxelizer.voxelize(device, &mut encoder, bvh, grid, &view);
    queue.submit([encoder.finish()]);
    read_sdf(device, queue, &texture, grid).unwrap()
}

fn voxels(grid: &SdfGrid) -> impl Iterator<Item = UVec3> + '_ {
    let n = grid.resolution;
    (0..n).flat_map(move |z| (0..n).flat_map(move |y| (0..n).map(move |x| UVec3::new(x, y, z))))
}

/// A cube rotated by `rotation`, faces wound counter-clockwise seen from outside.
fn cube(center: Vec3, half: f32, rotation: Quat) -> Vec<Triangle> {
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

/// A UV sphere with `segments` around and `rings` from pole to pole.
fn uv_sphere(radius: f32, segments: u32, rings: u32) -> Vec<Triangle> {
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
    for ring in 0..rings {
        for segment in 0..segments {
            let (a, b) = (point(ring, segment), point(ring, segment + 1));
            let (c, d) = (point(ring + 1, segment + 1), point(ring + 1, segment));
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
    let Some((device, queue)) = gpu() else { return };
    let (center, half) = (Vec3::new(0.5, -2.0, 1.0), 0.75);
    // The sign comes from counting crossings along one ray, which miscounts where the ray
    // passes exactly through an edge. Axis-aligned, this cube on this grid gets 38 of 50,653
    // voxels wrong that way; rotated, its edges are almost never hit exactly.
    let rotation = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let bvh = Bvh::build(&cube(center, half, rotation), 4).unwrap();
    // Not a multiple of the workgroup size, and rows need padding on readback.
    let grid = SdfGrid::fit(&bvh.bounds(), 37, 4).unwrap();
    let values = voxelize(&device, &queue, &bvh, &grid);

    for index in voxels(&grid) {
        let p = grid.voxel_center(index);
        let value = values[grid.linear_index(index)];
        let expected = bvh.closest_distance(p);
        assert!(
            (value.abs() - expected).abs() <= 1e-5 * (1.0 + expected),
            "voxel {index}: GPU {value}, CPU {expected}"
        );
        let local = rotation.inverse() * (p - center);
        let inside = (local.abs() - half).max_element() < 0.0;
        if expected > 1e-3 {
            assert_eq!(
                value < 0.0,
                inside,
                "voxel {index} at {p} has the wrong sign"
            );
        }
    }
}

#[test]
fn large_sphere_round_trips() {
    let Some((device, queue)) = gpu() else { return };
    let radius = 1.0;
    // More triangles than the old fixed 8,192-entry buffers held.
    let triangles = uv_sphere(radius, 160, 81);
    assert!(triangles.len() > 8192);
    let bvh = Bvh::build(&triangles, 4).unwrap();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-radius), Vec3::splat(radius)), 48, 4).unwrap();
    let values = voxelize(&device, &queue, &bvh, &grid);

    // Tolerated until the sign comes from generalized winding numbers. The kernel counts
    // crossings along one ray, and a ray that lands exactly on an edge shared by two
    // triangles counts that crossing twice or not at all, flipping the voxel's sign. With
    // this many edges, drivers that round differently hit a few: Mesa's llvmpipe does, a
    // Radeon GPU does not. Each wrongly signed voxel adds a small stray patch of surface.
    // Winding numbers remove the cause; tighten both limits to zero when they land.
    const MAX_WRONG_SIGN_VOXELS: f32 = 0.0005;
    const MAX_STRAY_VERTICES: f32 = 0.01;

    let wrong_signs = voxels(&grid)
        .filter(|&index| {
            let distance = grid.voxel_center(index).length() - radius;
            let value = values[grid.linear_index(index)];
            distance.abs() > grid.voxel_size && (value < 0.0) != (distance < 0.0)
        })
        .count();

    let mesh = surface_nets(&grid, &values);
    assert!(!mesh.is_empty());
    let stray = mesh
        .positions
        .iter()
        .filter(|p| (p.length() - radius).abs() >= grid.voxel_size)
        .count();

    eprintln!(
        "{wrong_signs} of {} voxels have the wrong sign; {stray} of {} vertices are more than a voxel off",
        grid.voxel_count(),
        mesh.positions.len()
    );
    assert!(
        wrong_signs as f32 <= MAX_WRONG_SIGN_VOXELS * grid.voxel_count() as f32,
        "{wrong_signs} voxels have the wrong sign"
    );
    assert!(
        stray as f32 <= MAX_STRAY_VERTICES * mesh.positions.len() as f32,
        "{stray} vertices are more than a voxel off the sphere"
    );

    let volume = mesh.signed_volume();
    let expected = 4.0 / 3.0 * PI * radius.powi(3);
    assert!(
        (volume - expected).abs() / expected < 0.02,
        "volume {volume}, expected {expected}"
    );
}
