//! How the work is done: that it can be stopped, and what happens if it fails.

use std::{
    pin::pin,
    task::{Context, Waker},
};

use super::*;

#[test]
fn it_can_be_stopped_while_it_works() {
    let (mesh, voxel) = mesh(block);
    let mut model = Formula(block);
    let mut work = pin!(recognise(&mesh, voxel, &mut model));
    // Whoever waits gets a turn now and then, and can drop the work then.
    let mut turns = 0;
    let mut context = Context::from_waker(Waker::noop());
    while work.as_mut().poll(&mut context).is_pending() {
        turns += 1;
    }
    assert!(turns > 10, "{turns}");
}

#[test]
fn a_failure_is_passed_on() {
    struct Broken;
    impl Distances for Broken {
        type Error = &'static str;
        async fn at(&mut self, _points: &[Vec3]) -> Result<Vec<f32>, Self::Error> {
            Err("the GPU is gone")
        }
    }
    let (mesh, voxel) = mesh(block);
    let failure = block_on(recognise(&mesh, voxel, &mut Broken)).err();
    assert_eq!(failure, Some("the GPU is gone"));
}
