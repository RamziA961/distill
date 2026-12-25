//! How fast the 3D view is drawn, for the top bar: the rate while something changes, as the
//! window is drawn only a few times a second while nothing does.

use bevy::prelude::*;
use bevy_egui::egui;

use super::Editor;
use crate::pace::Idle;

/// How long frames are counted for, in seconds: a number that changes faster cannot be read.
const COUNTED_SECONDS: f32 = 0.5;

/// Frames counted, and the rate last worked out from them.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FrameRate {
    frames: u32,
    seconds: f32,
    /// Frames a second.
    rate: Option<f32>,
}

impl FrameRate {
    /// Counts a frame that took `seconds`, or while `idle` starts again, keeping the rate.
    fn count(&mut self, seconds: f32, idle: bool) {
        if idle {
            (self.frames, self.seconds) = (0, 0.0);
            return;
        }
        self.frames += 1;
        self.seconds += seconds;
        if self.seconds >= COUNTED_SECONDS {
            self.rate = Some(self.frames as f32 / self.seconds);
            (self.frames, self.seconds) = (0, 0.0);
        }
    }
}

pub(super) fn count_frames(
    mut editor: ResMut<Editor>,
    time: Res<Time<Real>>,
    idle: Option<Res<Idle>>,
) {
    let idle = idle.is_some_and(|idle| idle.0);
    editor.frame_rate.count(time.delta_secs(), idle);
}

/// Writes the rate, faintly, once there is one.
pub(super) fn label(ui: &mut egui::Ui, frame_rate: FrameRate) {
    let Some(rate) = frame_rate.rate else {
        return;
    };
    let text = egui::RichText::new(format!("{rate:.0} fps")).small().weak();
    ui.add(egui::Label::new(text).selectable(false))
        .on_hover_text(format!(
            "Frames drawn a second while something changes: {:.1} ms each. While nothing does, \
             the view is drawn less often, to spare the GPU.",
            1000.0 / rate
        ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_is_that_of_the_frames_drawn_while_not_idle() {
        let mut counted = FrameRate::default();
        for _ in 0..30 {
            counted.count(0.02, false);
        }
        assert!((counted.rate.unwrap() - 50.0).abs() < 0.1);
        for _ in 0..30 {
            counted.count(0.1, true);
        }
        assert!(
            (counted.rate.unwrap() - 50.0).abs() < 0.1,
            "kept while idle"
        );
    }
}
