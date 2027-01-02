//! Tests copying a field back to the CPU without waiting for the GPU.

use distill_core::{Field, SdfGrid, SparseField};
use distill_gpu::{SparseSdf, read_sparse, start_read_sparse};
use futures_lite::future::block_on;
use glam::{UVec3, Vec3};

use crate::{gpu, voxels};

#[test]
fn a_copy_started_without_waiting_arrives_whole() {
    let (device, queue) = gpu();
    // The grid's sides all differ, so that rows, layers and their counts cannot be mixed up, and
    // none of them is a whole number of cells. Its voxels are not one unit wide, so that a
    // missing conversion between model units and voxels shows.
    let grid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 0.25,
        resolution: UVec3::new(20, 13, 7),
    };
    // A plane across x, half a voxel from the voxel centres. All values are then whole and half
    // voxels below 2048, which half floats hold exactly.
    let values: Vec<f32> = voxels(&grid)
        .map(|v| (v.x as f32 - 9.5) * grid.voxel_size)
        .collect();
    let sent = SparseField::from_dense(&Field::new(grid, &values).unwrap());
    assert!(sent.brick_count() > 0);
    let field = SparseSdf::upload(&device, &queue, &sent).unwrap();

    let pending = start_read_sparse(&device, &queue, &field);
    let mut polls = 0;
    while !pending.is_ready(&device).unwrap() {
        polls += 1;
        assert!(polls < 10_000, "the copy never arrived");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    // Finish on another thread, as the app does.
    let read = std::thread::spawn(move || block_on(pending.finish()).unwrap())
        .join()
        .unwrap();
    for read in [read, read_sparse(&device, &queue, &field).unwrap()] {
        assert_eq!(read.grid(), grid);
        assert_eq!(read.coarse(), sent.coarse());
        assert_eq!(read.table(), sent.table());
        assert_eq!(read.bricks(), sent.bricks());
    }
}
