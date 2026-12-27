//! Measures the model in the 3D view. Only one tool is on at a time, chosen in the toolbar. The
//! ruler measures between two points on the surface. The gauge measures the wall at a point on
//! the surface, and the gaps on both sides of it.
//!
//! Both work in model units, and on the surface that the preview draws, so they ignore the part
//! that a section cuts away. The model's size and volume are also computed here, for the key.
//! All of this uses a copy of the field that the preview draws. It is read back from the GPU
//! after a change, once the pipeline has settled.

mod field;
mod gauge;
mod ruler;
mod section;
mod view;

use bevy::{prelude::*, render::renderer::RenderDevice};
use bevy_egui::EguiPrimaryContextPass;

use crate::source_view::result_is_shown;
pub use field::ModelTotals;
use view::{Frame, Labels, Surface, View};

/// How far the cursor may move between pressing and releasing the button for this to be a click
/// and not a drag, in logical pixels.
const CLICK_PIXELS: f32 = 4.0;

/// The colour of the mark at the point under the cursor.
const HOVER_COLOR: Color = Color::WHITE;

/// A measuring tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Ruler,
    Gauge,
}

/// The measuring tool that is on, if one is.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measure(pub Option<Tool>);

/// The group for the tools' lines. They are drawn on top of the model, so they are visible
/// through it.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct MeasureGizmos;

pub struct MeasurePlugin;

impl Plugin for MeasurePlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<MeasureGizmos>()
            .init_resource::<Measure>()
            .init_resource::<field::ModelField>()
            .init_resource::<ModelTotals>()
            .init_resource::<Labels>()
            .init_resource::<ruler::Ruler>()
            .init_resource::<gauge::Gauge>()
            .add_systems(Startup, configure)
            .add_systems(
                Update,
                (
                    view::clear_labels,
                    // There is no GPU device in tests of the editor alone.
                    field::read_field.run_if(resource_exists::<RenderDevice>),
                    (section::section_extent, ruler::measure, gauge::measure)
                        .chain()
                        .run_if(result_is_shown),
                )
                    .chain()
                    .after(super::section_gizmo::SectionHandles)
                    .before(crate::camera::CameraControls),
            )
            .add_systems(EguiPrimaryContextPass, view::draw_labels);
    }
}

fn configure(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<MeasureGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 2.0;
}

/// A press of the left button. It becomes a click if the button is released near where it was
/// pressed.
#[derive(Debug, Default)]
struct Click(Option<Vec2>);

impl Click {
    /// Starts a press with the cursor at `cursor`.
    fn press(&mut self, cursor: Option<Vec2>) {
        self.0 = cursor;
    }

    /// Whether the button was released in this frame and the press was a click.
    fn clicked(&mut self, buttons: &ButtonInput<MouseButton>, cursor: Option<Vec2>) -> bool {
        let clicked = buttons.just_released(MouseButton::Left)
            && self
                .0
                .zip(cursor)
                .is_some_and(|(pressed, cursor)| pressed.distance(cursor) <= CLICK_PIXELS);
        if !buttons.pressed(MouseButton::Left) {
            self.0 = None;
        }
        clicked
    }
}

/// `value` with four significant figures, without an exponent.
pub(super) fn number(value: f32) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{value}");
    }
    let decimals = decimals(value);
    format!("{value:.decimals$}")
}

/// The number of decimals that gives `value` four significant figures, from none to six.
pub(super) fn decimals(value: f32) -> usize {
    if value == 0.0 || !value.is_finite() {
        return 0;
    }
    (3 - value.abs().log10().floor() as i32).clamp(0, 6) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_four_significant_figures() {
        assert_eq!(number(12.3456), "12.35");
        assert_eq!(number(0.123456), "0.1235");
        assert_eq!(number(-3.0), "-3.000");
        assert_eq!(number(1234.5), "1234");
        assert_eq!(number(0.0), "0");
    }
}
