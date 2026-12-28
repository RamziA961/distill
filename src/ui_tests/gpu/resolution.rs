//! Tests that the 3D view can be drawn with fewer pixels, by drawing it into images.

use test_tag::tag;

use super::picture::{app_with_cow, picture};
use crate::view::resolution::PixelSize;

/// With larger pixels, the view shows the same in the same place, only softer. With the smallest
/// ones, it is exactly as if the app did nothing.
#[tag(resolution)]
#[test]
fn a_view_with_larger_pixels_shows_the_same() {
    let mut app = app_with_cow();
    let plain = picture(&mut app, None);
    let sharp = picture(&mut app, Some(PixelSize(1)));
    let soft = picture(&mut app, Some(PixelSize(2)));

    assert!(plain == sharp, "the smallest pixels change the picture");
    let differences: Vec<u32> = (sharp.iter().zip(soft.iter()))
        .map(|(sharp, soft)| sharp.abs_diff(*soft).into())
        .collect();
    let average = differences.iter().sum::<u32>() as f32 / differences.len() as f32;
    // It is softer, so some pixels differ. If it were in another place or had another size, far
    // more would.
    assert!((0.05..1.5).contains(&average), "{average}");
}
