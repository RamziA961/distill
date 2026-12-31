//! Tests what can be asked about the graphics card itself.

use distill_gpu::card_memory;

use super::*;

/// The limits are far apart, and only there to notice an answer that is not a number of bytes.
#[test]
fn the_driver_says_how_much_memory_there_is() {
    let memory = card_memory(&adapter()).expect("the driver says it");
    assert!((128 << 20..1 << 40).contains(&memory.total), "{memory:?}");
}

#[test]
fn what_this_program_allocates_counts_as_its_own() {
    const SIZE: u64 = 256 << 20;
    let adapter = adapter();
    let (device, queue) = device(&adapter, wgpu::Features::empty());
    let used = || card_memory(&adapter).and_then(|memory| memory.used_here);
    let Some(before) = used() else {
        eprintln!("This driver does not say how much is in use.");
        return;
    };
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: SIZE,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    // Some drivers only find a place for a buffer once it is used.
    queue.write_buffer(&buffer, 0, &[1; 4]);
    queue.submit([]);
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the GPU answers");
    let after = used().unwrap();
    assert!(after >= before + SIZE, "{before} and then {after}");
}
