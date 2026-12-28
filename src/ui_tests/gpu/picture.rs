//! Pictures of the model, drawn as in the window, for tests to compare.

use std::sync::{Arc, Mutex};

use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, Viewport},
    render::{
        render_resource::TextureFormat,
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
};

use super::*;
use crate::view::resolution::PixelSize;

/// An app that shows the cow, whose pictures are complete.
pub(super) fn app_with_cow() -> TestApp {
    let mut render = crate::gpu::render_plugin();
    // Nothing may be missing from a picture because its shader is still compiling.
    render.synchronous_pipeline_compilation = true;
    let mut app = TestApp::rendering(Some(First::File(cow())), render);
    run_steps(&mut app);
    // The floor only moves below the model once the model has been measured.
    for _ in 0..100 {
        app.frame();
    }
    app
}

/// What a camera that looks at the model draws into the middle of an image of 200 x 160 pixels.
pub(super) fn picture(app: &mut TestApp, pixels: Option<PixelSize>) -> image::RgbaImage {
    let size = UVec2::new(200, 160);
    let world = app.app.world_mut();
    let mut target = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
    target.asset_usage = RenderAssetUsages::RENDER_WORLD;
    let target = world.resource_mut::<Assets<Image>>().add(target);
    let mut camera = world.spawn((
        Camera3d::default(),
        Camera {
            order: -1,
            viewport: Some(Viewport {
                physical_position: UVec2::new(30, 20),
                physical_size: UVec2::new(141, 101),
                ..default()
            }),
            ..default()
        },
        RenderTarget::Image(target.clone().into()),
        Transform::from_xyz(1.0, 2.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    if let Some(pixels) = pixels {
        camera.insert(pixels);
    }
    let camera = camera.id();
    app.settle();
    let drawn = Arc::new(Mutex::new(None));
    let put = drawn.clone();
    (app.app.world_mut())
        .spawn(Screenshot::image(target))
        .observe(move |event: On<ScreenshotCaptured>| {
            *put.lock().unwrap() = event.image.data.clone();
        });
    app.run_until(|_| drawn.lock().unwrap().is_some());
    app.app.world_mut().despawn(camera);
    let bytes = drawn.lock().unwrap().take().unwrap();
    image::RgbaImage::from_raw(size.x, size.y, bytes).unwrap()
}
