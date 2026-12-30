//! A voxelized sphere that is seen straight on, from +Z.

use bevy::{camera::visibility::RenderLayers, prelude::*};
use distill_bevy::SdfData;
use distill_core::SdfGrid;

use super::{camera, light, preview_of};
use crate::{headless_app, new_image, spawn_sphere};

pub(super) const RADIUS: f32 = 1.0;
/// The distance from the camera to the sphere's centre.
pub(super) const DISTANCE: f32 = 4.0;
const FOV: f32 = std::f32::consts::FRAC_PI_4;
/// Nothing that is drawn can have this colour.
pub(super) const CLEAR: Color = Color::srgb(1.0, 0.0, 1.0);

/// An app that draws the sphere into an image of `size` by `size` pixels, with a light that
/// shines in `towards`. Returns the app, the image, and the sphere's grid.
pub(super) fn sphere(size: u32, towards: Vec3) -> (App, Handle<Image>, SdfGrid) {
    let mut app = headless_app();
    app.insert_resource(ClearColor(CLEAR))
        .insert_resource(GlobalAmbientLight::NONE);
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, RADIUS);
    let preview = preview_of(&mut app, sphere);

    let world = app.world_mut();
    let grid = world.get::<SdfData>(sphere).unwrap().grid;
    let centre = world.get::<Transform>(preview).unwrap().translation;
    // The source mesh is directly behind the preview, so keep it out of the image.
    world.entity_mut(sphere).insert(RenderLayers::layer(1));
    let image = new_image(world, size);
    let place =
        Transform::from_translation(centre + DISTANCE * Vec3::Z).looking_at(centre, Vec3::Y);
    world.spawn(camera(place, FOV, &image));
    world.spawn(light(towards));
    (app, image, grid)
}

/// Half the width that the image covers at the sphere's centre.
pub(super) fn reach() -> f32 {
    DISTANCE * (FOV / 2.0).tan()
}

/// Pixels closer than this to the sphere's outline are not checked, in an image of `size` by
/// `size` pixels. The field is interpolated between voxels.
pub(super) fn margin(size: u32, voxel: f32) -> f32 {
    let pixel = 2.0 * reach() / size as f32;
    3.0 * pixel.max(voxel)
}

pub(super) fn is_clear(image: &Image, (x, y): (u32, u32)) -> bool {
    image.get_color_at(x, y).unwrap().to_srgba() == CLEAR.to_srgba()
}
