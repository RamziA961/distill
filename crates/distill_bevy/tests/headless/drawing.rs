//! Tests what the 3D view draws, by drawing into images.

mod front;
mod raymarch;
mod section;
mod thin_walls;

use bevy::{camera::RenderTarget, core_pipeline::tonemapping::Tonemapping, prelude::*};
use distill_bevy::RaymarchRenderTarget;

use crate::{Slot, capture, update_until};

/// Every pixel of an image that is `size` pixels wide and high.
fn pixels(size: u32) -> impl Iterator<Item = (u32, u32)> {
    (0..size).flat_map(move |y| (0..size).map(move |x| (x, y)))
}

/// Where the middle of a pixel is in an image that is `size` pixels wide and high: from -1 to 1,
/// to the right and upwards. The rows of an image go downwards.
fn in_view(size: u32, (x, y): (u32, u32)) -> Vec2 {
    let across = |i: u32| (i as f32 + 0.5) / size as f32 * 2.0 - 1.0;
    Vec2::new(across(x), -across(y))
}

/// The preview of `source`, once it has been spawned.
fn preview_of(app: &mut App, source: Entity) -> Entity {
    let mut preview = None;
    update_until(app, "the raymarch target", |world| {
        let mut targets = world.query::<(Entity, &RaymarchRenderTarget)>();
        preview = targets
            .iter(world)
            .find(|(_, target)| target.source_entity == source)
            .map(|(entity, _)| entity);
        preview.is_some()
    });
    preview.unwrap()
}

/// A camera at `place` that draws into `image`. `fov` is its vertical field of view.
fn camera(place: Transform, fov: f32, image: &Handle<Image>) -> impl Bundle {
    (
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection { fov, ..default() }),
        RenderTarget::Image(image.clone().into()),
        Tonemapping::None,
        place,
    )
}

/// A light that shines in `direction`. It is bright enough to see the shading, but not so bright
/// that the image saturates.
fn light(direction: Vec3) -> impl Bundle {
    (
        DirectionalLight {
            illuminance: 2_000.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(direction, Vec3::Y),
    )
}

/// What cameras have drawn into `images`, from the first frame for which `ready` returns true.
/// In the first frames, some materials may not be ready yet, so `ready` has to look for what
/// should be visible.
fn drawn<const N: usize>(
    app: &mut App,
    what: &str,
    images: [&Handle<Image>; N],
    mut ready: impl FnMut(&[Image; N]) -> bool,
) -> [Image; N] {
    let slots = images.map(|_| Slot::default());
    let mut drawn = None;
    update_until(app, what, |world| {
        let frames = slots.each_ref().map(|slot| slot.lock().unwrap().take());
        if frames.iter().all(Option::is_some) {
            let frames = frames.map(Option::unwrap);
            if ready(&frames) {
                drawn = Some(frames);
                return true;
            }
        }
        for (image, slot) in images.iter().zip(&slots) {
            capture(world, image, slot);
        }
        false
    });
    drawn.unwrap()
}
