use bevy::prelude::*;

use super::configuration::CameraConfiguration;
use super::marker::CameraMarker;
use super::pointer::ViewPointerTaken;
use super::systems::{controls::orbit_camera_system, views::camera_view_system};

/// The systems that move the camera. What takes the pointer from them runs before.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CameraControls;

#[derive(Clone, Default)]
pub struct CameraPlugin<C>
where
    C: CameraMarker + Component + Clone,
{
    pub configuration: CameraConfiguration<C>,
}

impl<C> Plugin for CameraPlugin<C>
where
    C: CameraMarker + Component + Clone,
{
    fn build(&self, app: &mut App) {
        app.insert_resource(self.configuration.clone())
            .init_resource::<ViewPointerTaken>()
            .add_systems(
                Update,
                (camera_view_system::<C>, orbit_camera_system::<C>)
                    .chain()
                    .in_set(CameraControls),
            );
    }
}
