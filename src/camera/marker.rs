use bevy::prelude::*;

pub trait CameraMarker {}

/// The camera the fly controls move, and the 3D view is drawn through.
#[derive(Component, Clone, Default)]
pub struct CameraMarkerPrimary;

impl CameraMarker for CameraMarkerPrimary {}
