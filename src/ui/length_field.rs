//! The field in which the user types or drags a length.

use std::ops::RangeInclusive;

use bevy_egui::egui;

use crate::lengths::decimals;

/// A field for a length, which can be typed, or dragged by a hundredth of itself per pixel.
/// Returns the new length if the user changed it.
///
/// The field shows all of `value`, so clicking into it and leaving it changes nothing. egui drops
/// the text that is being typed if the value is not the same in the next frame. A caller that
/// stores the length in another form, such as in model units, therefore has to pass it through
/// [`crate::lengths::rounded`], which removes the error of converting it back.
pub fn length_field(
    ui: &mut egui::Ui,
    value: f64,
    range: RangeInclusive<f64>,
    suffix: &str,
) -> (egui::Response, Option<f64>) {
    let mut edited = value;
    let written = value.to_string();
    let written = written.split_once('.').map_or(0, |(_, after)| after.len());
    let response = ui.add(
        egui::DragValue::new(&mut edited)
            .speed(value.abs() * 0.01)
            .range(range)
            .clamp_existing_to_range(false)
            .max_decimals(written.max(decimals(value as f32)))
            .suffix(suffix),
    );
    (response, (edited != value).then_some(edited))
}
