//! Tests that every view of the model is drawn. Each has a shader of its own.

use bevy::prelude::*;
use distill_bevy::{PreviewView, RaymarchRenderTarget};
use test_tag::tag;

use super::picture::{app_with_cow, picture};

#[tag(views)]
#[test]
fn every_view_shows_the_model() {
    let mut app = app_with_cow();
    let views = [
        PreviewView::Shaded,
        PreviewView::StepCount,
        PreviewView::ThinWalls,
        PreviewView::Sign,
    ];
    let pictures = views.map(|view| {
        app.app.world_mut().insert_resource(view);
        picture(&mut app, None)
    });
    // If the shader of a view does not work, the picture is the same as without the model.
    let mut models =
        (app.app.world_mut()).query_filtered::<&mut Visibility, With<RaymarchRenderTarget>>();
    for mut visibility in models.iter_mut(app.app.world_mut()) {
        *visibility = Visibility::Hidden;
    }
    let without = picture(&mut app, None);
    for (view, picture) in views.iter().zip(&pictures) {
        let differ = (picture.pixels().zip(without.pixels()))
            .filter(|(with, without)| with != without)
            .count();
        assert!(differ > 500, "{view:?} only changes {differ} pixels");
    }
}
