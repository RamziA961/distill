//! Tests how much of the window the panels take.

use bevy::prelude::*;

use super::{TestApp, edited};
use crate::view::camera::MainCamera;

/// The distance from the left of the window to the 3D view, which is the width of the pipeline
/// panel.
fn pipeline_width(app: &mut TestApp) -> u32 {
    app.settle();
    let world = app.app.world_mut();
    let mut cameras = world.query_filtered::<&Camera, With<MainCamera>>();
    let camera = cameras.single(world).expect("there is one");
    let viewport = camera.viewport.as_ref().expect("it is beside the panels");
    viewport.physical_position.x
}

/// The panel does not shrink to the little that is in it.
#[test]
fn the_pipeline_is_as_wide_with_nothing_open() {
    let empty = pipeline_width(&mut TestApp::new(None));
    let open = pipeline_width(&mut edited());
    assert_eq!(empty, open);
    assert!(empty >= 300, "{empty}");
}
