//! A slider for a number that can only have a few values.

use bevy_egui::egui;

/// The size of the slider with its value, and of the value alone, in logical pixels.
const SIZE: egui::Vec2 = egui::vec2(280.0, 20.0);
const VALUE_WIDTH: f32 = 36.0;

/// A slider that jumps between the values in `steps`, which go up, with the chosen one next to it:
/// `ui.add(StepSlider::new(&mut detail, &[64, 128, 256]))`.
///
/// A value that is not one of the steps stays as it is until the user moves the slider.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct StepSlider<'a> {
    value: &'a mut u32,
    steps: &'a [u32],
}

impl<'a> StepSlider<'a> {
    pub fn new(value: &'a mut u32, steps: &'a [u32]) -> Self {
        Self { value, steps }
    }
}

impl egui::Widget for StepSlider<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Self { value, steps } = self;
        let last = steps.len().saturating_sub(1);
        let mut step = steps.partition_point(|step| *step < *value).min(last);
        let row = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(SIZE, row, |ui| {
            let space = ui.spacing_mut();
            space.slider_width = SIZE.x - VALUE_WIDTH - space.item_spacing.x;
            let slider = ui.add(egui::Slider::new(&mut step, 0..=last).show_value(false));
            if slider.changed()
                && let Some(chosen) = steps.get(step)
            {
                *value = *chosen;
            }
            // The value has the same room whatever its length, so that the slider stays in place.
            let end = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(end, |ui| ui.label(value.to_string()));
            slider
        })
        .inner
    }
}
