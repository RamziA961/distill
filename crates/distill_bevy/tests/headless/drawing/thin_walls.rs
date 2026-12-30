//! Tests the thin-wall view by drawing a voxelized sphere from the front. Every normal of a
//! sphere goes through its centre, so the thickness of its wall is its diameter everywhere.

use bevy::prelude::*;
use distill_bevy::{PreviewView, ThinWalls};

use super::{
    drawn,
    front::{self, RADIUS, is_clear, margin, reach},
    in_view, pixels,
};

const IMAGE_SIZE: u32 = 96;

/// Draws the sphere in the thin-wall view, which marks walls thinner than `threshold`. Returns
/// the image and the size of a voxel.
fn render(threshold: f32) -> (Image, f32) {
    let (mut app, image, grid) = front::sphere(IMAGE_SIZE, Vec3::new(-0.3, -0.3, -1.0));
    // Do this after the sphere has opened, because that sets a threshold too.
    app.insert_resource(PreviewView::ThinWalls)
        .insert_resource(ThinWalls {
            threshold: Some(threshold),
        });
    let middle = (IMAGE_SIZE / 2, IMAGE_SIZE / 2);
    let [image] = drawn(&mut app, "the sphere", [&image], |[image]| {
        !is_clear(image, middle)
    });
    (image, grid.voxel_size)
}

/// The pixels well inside the sphere's outline, where the surface faces the camera.
fn on_sphere(voxel: f32) -> impl Iterator<Item = (u32, u32)> {
    let inside = RADIUS - margin(IMAGE_SIZE, voxel);
    pixels(IMAGE_SIZE).filter(move |&pixel| in_view(IMAGE_SIZE, pixel).length() * reach() < inside)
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
