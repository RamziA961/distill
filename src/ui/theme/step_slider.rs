//! A slider for a number that can only have a few values.

use bevy_egui::egui;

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
        ui.horizontal(|ui| {
            let slider = ui.add(egui::Slider::new(&mut step, 0..=last).show_value(false));
            if slider.changed()
                && let Some(chosen) = steps.get(step)
            {
                *value = *chosen;
            }
            ui.label(value.to_string());
            slider
        })
        .inner
    }
}
