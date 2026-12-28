//! The rate at which the 3D view is drawn, for the top bar. This is the rate while something is
//! changing. While nothing changes, the window is only drawn a few times per second, which does
//! not count.

use bevy::prelude::*;
use bevy_egui::egui;

use super::Editor;
use crate::pace::Idle;

/// How long to count frames before showing a new number, in seconds. A number that changes
/// faster cannot be read.
const COUNTED_SECONDS: f32 = 0.5;

/// The frames counted so far, and the last rate.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FrameRate {
    frames: u32,
    seconds: f32,
    /// Frames per second.
    rate: Option<f32>,
}

impl FrameRate {
    /// Counts a frame that took `seconds`. While the app is `idle`, starts counting again but
    /// keeps the last rate.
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

/// Shows the rate in quiet text, once there is one.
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
