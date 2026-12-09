use bevy::prelude::*;
use std::{f32::consts::FRAC_PI_2, marker::PhantomData};

use super::marker::CameraMarker;

#[derive(Resource, Clone, Debug)]
pub struct CameraConfiguration<C>
where
    C: CameraMarker + Component + Clone,
{
    /// How far a drag turns the camera, in radians per logical pixel.
    pub orbit_sensitivity: f32,
    /// How far the camera may tilt above or below level, in radians.
    pub pitch_limit: f32,
    /// How much one line of the wheel scales the distance to the target.
    pub zoom_per_line: f32,
    /// How close to and far from its target the camera may go, in world units.
    pub min_distance: f32,
    pub max_distance: f32,
    _marker: PhantomData<C>,
}

impl<C> Default for CameraConfiguration<C>
where
    C: CameraMarker + Component + Clone,
{
    fn default() -> Self {
        Self {
            orbit_sensitivity: 0.006,
            pitch_limit: FRAC_PI_2 - 0.01,
            zoom_per_line: 1.15,
            min_distance: 0.2,
            max_distance: 1000.0,
            _marker: PhantomData,
        }
    }
}
