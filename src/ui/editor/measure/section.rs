//! The size of the solid where the section cuts it, as a rectangle around it on the plane.

use std::sync::Arc;

use bevy::{
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use distill_bevy::SectionView;
use distill_core::Field;

use super::{MeasureGizmos, View};
use crate::measure::ModelTotals;

/// The colour of the rectangle around the solid where the section cuts it.
const SECTION_EXTENT_COLOR: Color = Color::srgb(0.2, 0.8, 1.0);

/// The rectangle around the solid where the section cuts it, as its corners in the space of the
/// model's grid. It is kept together with the section and the copy of the field that it belongs
/// to. On a large grid, finding it takes several milliseconds, so the search runs on another
/// thread.
#[derive(Default)]
pub(super) struct SectionExtent {
    found_for: Option<ExtentKey>,
    corners: Option<[Vec3; 4]>,
    finding: Option<(ExtentKey, Task<Option<[Vec3; 4]>>)>,
}

/// The section and the copy of the field that a rectangle belongs to.
type ExtentKey = (SectionView, u64);

/// While the section is on, keeps the rectangle around the solid where it is cut. Draws it on
/// the plane, and passes its size to the key.
///
/// When the section or the field changes, the rectangle is searched for again on another thread.
/// The last rectangle stays until the search ends. A new search only starts once the last one
/// has ended, so that they do not pile up during a drag.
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

/// The corners of the rectangle around the solid of `field` where `section` cuts it, or `None`
/// if it does not.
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

/// Two unit axes in the plane that faces `direction`, perpendicular to each other. If the plane
/// faces along one of the model's axes, these are the other two, so that the sides of the
/// rectangle follow them.
fn plane_axes(direction: Vec3) -> (Vec3, Vec3) {
    let normal = direction.normalize();
    let along = |axis: Vec3| normal.dot(axis).abs();
    // Use the axis that is least aligned with the normal, or the first of several that are
    // equal.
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
