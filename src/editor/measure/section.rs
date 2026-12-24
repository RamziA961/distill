//! How large the solid is where the section cuts it: the rectangle around it, on the plane.

use std::sync::Arc;

use bevy::{
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use distill_bevy::SectionView;
use distill_core::Field;

use super::{MeasureGizmos, ModelTotals, View};

/// The colour of the rectangle around the solid the section cuts.
const SECTION_EXTENT_COLOR: Color = Color::srgb(0.2, 0.8, 1.0);

/// The rectangle around the solid the section cuts, as its corners in the model's grid
/// space, kept for the section and the copy of the field it was found for; and a search
/// for it on another thread, as it takes several milliseconds on a large grid.
#[derive(Default)]
pub(super) struct SectionExtent {
    found_for: Option<ExtentKey>,
    corners: Option<[Vec3; 4]>,
    finding: Option<(ExtentKey, Task<Option<[Vec3; 4]>>)>,
}

/// The section and the copy of the field a rectangle is found for.
type ExtentKey = (SectionView, u64);

/// While the section is on, keeps the rectangle around the solid it cuts, found again on
/// another thread when the section or the field changes, draws it on the plane and gives
/// its size to the key. Until a search ends the last rectangle stays, and a new one starts
/// only once the last has ended, so a drag does not pile them up.
pub(super) fn section_extent(
    section: Res<SectionView>,
    view: View,
    mut totals: ResMut<ModelTotals>,
    mut gizmos: Gizmos<MeasureGizmos>,
    mut extent: Local<SectionExtent>,
) {
    totals.section = None;
    let (Some(frame), Some(copy)) = (
        view.frame().filter(|_| section.enabled),
        view.field.copy.as_ref(),
    ) else {
        *extent = SectionExtent::default();
        return;
    };
    if let Some((key, task)) = extent.finding.as_mut()
        && let Some(corners) = block_on(poll_once(task))
    {
        extent.found_for = Some(*key);
        extent.corners = corners;
        extent.finding = None;
    }
    let wanted = (*section, copy.number);
    if extent.finding.is_none() && extent.found_for != Some(wanted) {
        let (section, field) = (*section, Arc::clone(&copy.field));
        let task = AsyncComputeTaskPool::get()
            .spawn(async move { corners(&section, &Field::sparse(&field)) });
        extent.finding = Some((wanted, task));
    }
    let Some(corners) = extent.corners else {
        return;
    };
    for i in 0..4 {
        gizmos.line(
            frame.world(corners[i]),
            frame.world(corners[(i + 1) % 4]),
            SECTION_EXTENT_COLOR,
        );
    }
    totals.section = Some(Vec2::new(
        corners[0].distance(corners[1]),
        corners[1].distance(corners[2]),
    ));
}

/// The corners of the rectangle around the solid of `field` that `section` cuts, if it cuts
/// any.
fn corners(section: &SectionView, field: &Field) -> Option<[Vec3; 4]> {
    let point = section.point(&field.grid);
    let (u, v) = plane_axes(section.direction);
    let (min, max) = field.extent_in_plane(point, u, v)?;
    let corners = [
        (min.x, min.y),
        (max.x, min.y),
        (max.x, max.y),
        (min.x, max.y),
    ];
    Some(corners.map(|(a, b)| point + u * a + v * b))
}

/// Two unit axes in the plane facing `direction`, square to each other: the model's other
/// two axes when it faces along one, so the rectangle's sides follow them.
fn plane_axes(direction: Vec3) -> (Vec3, Vec3) {
    let normal = direction.normalize();
    let along = |axis: Vec3| normal.dot(axis).abs();
    // The axis least along the normal, the first of any tied.
    let axis = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .min_by(|a, b| along(*a).total_cmp(&along(*b)))
        .unwrap_or(Vec3::X);
    let u = (axis - normal * normal.dot(axis)).normalize();
    (u, normal.cross(u))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plane_square_to_an_axis_lies_along_the_others() {
        assert_eq!(plane_axes(Vec3::X), (Vec3::Y, Vec3::Z));
        assert_eq!(plane_axes(Vec3::Z), (Vec3::X, Vec3::Y));
        let (u, v) = plane_axes(-Vec3::Y);
        assert_eq!((u, v.abs()), (Vec3::X, Vec3::Z));
        let tilted = Vec3::new(1.0, 2.0, 3.0).normalize();
        let (u, v) = plane_axes(tilted);
        for dot in [u.dot(v), u.dot(tilted), v.dot(tilted)] {
            assert!(dot.abs() < 1e-6);
        }
    }
}
