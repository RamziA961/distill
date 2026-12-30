//! Tests what can be asked about the graphics card itself.

use distill_gpu::card_memory;

use super::*;

/// The limits are far apart, and only there to notice an answer that is not a number of bytes.
#[test]
fn the_driver_says_how_much_memory_there_is() {
    let memory = card_memory(&adapter()).expect("the driver says it");
    assert!((128 << 20..1 << 40).contains(&memory.bytes), "{memory:?}");
}
