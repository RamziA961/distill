//! The part of the settings that shows how much graphics memory there is, and who uses it. The
//! detail of the grid is chosen next to it, and takes most of what distill uses.

use bevy_egui::egui;
use distill_gpu::CardMemory;

use crate::ui::theme::{self, INFO, Meter, SECONDARY, Tone};

/// What the user is told when hardly any memory is free.
const ALMOST_FULL: &str = "Graphics memory is almost full. Lower the detail if distill or other \
                           programs get slow.";

/// Shows `memory`, or says that it is not known.
pub fn show(ui: &mut egui::Ui, memory: Option<CardMemory>) {
    let name = "Graphics memory";
    let Some(memory) = memory else {
        ui.label(name);
        theme::quiet(ui, unknown());
        return;
    };
    ui.label(format!("{name}: {}", written(memory.total)));
    let Some(used) = Use::of(memory) else {
        theme::quiet(
            ui,
            "This graphics card does not say how much of it is in use.",
        );
        return;
    };
    let Use {
        here,
        elsewhere,
        rest,
    } = used;
    let part = |bytes: u64| bytes as f32 / memory.total as f32;
    let text = |who, bytes| format!("{who}: {}", written(bytes));
    let meter = Meter::new(name).share(&text("distill", here), part(here), INFO);
    ui.add(match elsewhere {
        Some(bytes) => meter
            .share(&text("Other programs", bytes), part(bytes), SECONDARY)
            .rest(&text("Free", rest)),
        None => meter.rest(&text("Free or used by others", rest)),
    });
    if used.is_almost_all() {
        theme::message(ui, Tone::Warning, ALMOST_FULL);
    }
}

/// Why nothing is known about the memory.
fn unknown() -> &'static str {
    match cfg!(target_family = "wasm") {
        true => "Not available in a browser, which does not say how much there is.",
        false => "Not available, because the graphics card does not say how much there is.",
    }
}

/// Who uses the memory, in bytes. Together this is all of it.
struct Use {
    /// This program.
    here: u64,
    /// The other programs, if this is known.
    elsewhere: Option<u64>,
    rest: u64,
}

impl Use {
    /// `None` if the graphics card does not say. A driver only estimates what others use, and can
    /// let programs use more than there is, so the numbers are cut off where the memory ends.
    fn of(memory: CardMemory) -> Option<Self> {
        let here = memory.used_here?.min(memory.total);
        let left = memory.total - here;
        let elsewhere = memory.used_elsewhere.map(|used| used.min(left));
        Some(Self {
            here,
            elsewhere,
            rest: left - elsewhere.unwrap_or_default(),
        })
    }

    /// Whether less than a tenth of the memory is left.
    fn is_almost_all(&self) -> bool {
        let used = self.here + self.elsewhere.unwrap_or_default();
        self.rest < (used + self.rest) / 10
    }
}

/// `bytes` in the unit in which the memory of graphics cards is sold.
fn written(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_used_and_what_is_left_are_all_of_the_memory() {
        let of = |used_here, used_elsewhere| {
            let memory = CardMemory {
                total: 16,
                is_shared: false,
                used_here,
                used_elsewhere,
            };
            Use::of(memory).map(|used| (used.here, used.elsewhere, used.rest))
        };
        assert_eq!(of(Some(1), Some(3)), Some((1, Some(3), 12)));
        assert_eq!(of(Some(1), None), Some((1, None, 15)));
        assert_eq!(of(None, None), None);
        assert_eq!(of(Some(10), Some(9)), Some((10, Some(6), 0)));
        assert_eq!(of(Some(20), Some(1)), Some((16, Some(0), 0)));
    }

    #[test]
    fn less_than_a_tenth_left_is_almost_all() {
        let is_almost_all = |here, elsewhere, rest| {
            let used = Use {
                here,
                elsewhere,
                rest,
            };
            used.is_almost_all()
        };
        assert!(!is_almost_all(500, Some(400), 100));
        assert!(is_almost_all(500, Some(401), 99));
        assert!(is_almost_all(950, None, 50));
    }

    #[test]
    fn memory_is_written_as_it_is_sold() {
        assert_eq!(written(16 << 30), "16.0 GB");
        assert_eq!(written(1_610_612_736), "1.5 GB");
    }
}
