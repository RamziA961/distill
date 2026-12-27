//! Tests the thin-wall view by drawing a voxelized sphere from the front. Every normal of a
//! sphere goes through its centre, so the thickness of its wall is its diameter everywhere.

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::tonemapping::Tonemapping,
    prelude::*,
};

use super::{Slot, capture, headless_app, new_image, spawn_sphere, update_until};
use distill_bevy::{PreviewView, RaymarchRenderTarget, SdfData, ThinWalls};

const RADIUS: f32 = 1.0;
const IMAGE_SIZE: u32 = 96;
/// The distance from the camera to the sphere's centre, along +Z.
const DISTANCE: f32 = 4.0;
const FOV: f32 = std::f32::consts::FRAC_PI_4;
const CLEAR: Color = Color::srgb(1.0, 0.0, 1.0);

/// Draws the sphere in the thin-wall view, which marks walls thinner than `threshold`. Returns
/// the image and the size of a voxel.
fn render(threshold: f32) -> (Image, f32) {
    let mut app = headless_app();
    app.insert_resource(ClearColor(CLEAR))
        .insert_resource(GlobalAmbientLight::NONE);
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, RADIUS);

    let mut target = None;
    update_until(&mut app, "the raymarch target", |world| {
        let mut targets = world.query::<(&RaymarchRenderTarget, &Transform)>();
        target = targets
            .iter(world)
            .find(|(t, _)| t.source_entity == sphere)
            .map(|(_, transform)| *transform);
        target.is_some()
    });
    let voxel = app.world().get::<SdfData>(sphere).unwrap().grid.voxel_size;
    let world = app.world_mut();
    // Do this after the sphere has opened, because that sets a threshold too.
    world.insert_resource(PreviewView::ThinWalls);
    world.insert_resource(ThinWalls {
        threshold: Some(threshold),
    });
    world.entity_mut(sphere).insert(RenderLayers::layer(1));

    let image = new_image(world, IMAGE_SIZE);
    let centre = target.unwrap().translation;
    world.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: FOV,
            ..default()
        }),
        RenderTarget::Image(image.clone().into()),
        Tonemapping::None,
        Transform::from_translation(centre + DISTANCE * Vec3::Z).looking_at(centre, Vec3::Y),
    ));
    world.spawn((
        DirectionalLight {
            illuminance: 2_000.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.3, -0.3, -1.0), Vec3::Y),
    ));

    let middle = (IMAGE_SIZE / 2, IMAGE_SIZE / 2);
    let slot = Slot::default();
    let mut frame = None;
    update_until(&mut app, "the sphere", |world| {
        if let Some(drawn) = slot.lock().unwrap().take()
            && drawn.get_color_at(middle.0, middle.1).unwrap().to_srgba() != CLEAR.to_srgba()
        {
            frame = Some(drawn);
            return true;
        }
        capture(world, &image, &slot);
        false
    });
    (frame.unwrap(), voxel)
}

/// The pixels well inside the sphere's outline, where the surface faces the camera.
fn on_sphere(voxel: f32) -> impl Iterator<Item = (u32, u32)> {
    let reach = DISTANCE * (FOV / 2.0).tan();
    let pixel = 2.0 * reach / IMAGE_SIZE as f32;
    let inside = RADIUS - 3.0 * pixel.max(voxel);
    (0..IMAGE_SIZE)
        .flat_map(|y| (0..IMAGE_SIZE).map(move |x| (x, y)))
        .filter(move |&(x, y)| {
            let ndc = |i: u32| (i as f32 + 0.5) / IMAGE_SIZE as f32 * 2.0 - 1.0;
            Vec2::new(ndc(x), ndc(y)).length() * reach < inside
        })
}

/// The pixels of `image` on the sphere for whose colour `wrong` returns true, as a message.
fn wrong_pixels(image: &Image, voxel: f32, wrong: impl Fn(LinearRgba) -> bool) -> Vec<String> {
    on_sphere(voxel)
        .filter_map(|(x, y)| {
            let color = image.get_color_at(x, y).unwrap().to_linear();
            wrong(color).then(|| format!("({x}, {y}): {color:?}"))
        })
        .collect()
}

#[test]
fn walls_thinner_than_the_threshold_are_marked() {
    // The diameter is 2, which is half of the threshold, 4. The colour is therefore orange, with
    // 0.425 times as much green as red. A highlight adds white, which is the same in every
    // channel, so measure each channel relative to blue.
    let (image, voxel) = render(2.0 * RADIUS * 2.0);
    let wrong = wrong_pixels(&image, voxel, |c| {
        let (red, green) = (c.red - c.blue, c.green - c.blue);
        !(red > 0.1 && (0.35..0.5).contains(&(green / red)))
    });
    assert!(
        wrong.is_empty(),
        "{} not marked: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
}

#[test]
fn walls_as_thick_as_the_threshold_are_not_marked() {
    // The sphere's own colour is green. Where nothing is marked, there is no more red than blue,
    // because both only come from the white of the highlight.
    let (image, voxel) = render(RADIUS);
    let wrong = wrong_pixels(&image, voxel, |c| {
        !(c.green - c.blue > 0.1 && (c.red - c.blue).abs() < 0.01)
    });
    assert!(
        wrong.is_empty(),
        "{} marked: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
}
