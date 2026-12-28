//! Shows that the model is still being computed, with a spinner in a corner of the 3D view. The text
//! under it says what the app is doing. All the words for this are here: the crates below the app
//! only say which [`Work`] is going on.

use bevy_egui::egui;
use distill_bevy::Work;

use super::toolbar::MARGIN;
use crate::ui::theme::space;

/// How long this takes to fade in and out, in seconds. This is long enough for it to be barely
/// visible during a change that only takes a few frames.
const FADE: f32 = 0.3;

/// The width of the spinner, in logical pixels.
const SPINNER_SIZE: f32 = 22.0;

/// Shows a spinner in the bottom right corner of `view` while there is `work` to do, and says what
/// it is. What is drawn may then still be the model from before the last change. `name` gives the
/// name of a step from its number.
pub(super) fn draw_progress(
    ctx: &egui::Context,
    view: egui::Rect,
    work: Option<Work>,
    name: impl Fn(usize) -> Option<String>,
) {
    let id = egui::Id::new("progress");
    // While shaders compile, a browser may draw nothing. Only a few frames are drawn before that,
    // so there is no time to fade in.
    let fade = match work {
        Some(Work::Compiling { .. }) => 0.0,
        _ => FADE,
    };
    let opacity = ctx.animate_bool_with_time(id, work.is_some(), fade);
    if opacity == 0.0 {
        return;
    }
    let text = work.map(|work| describe(&work, name)).unwrap_or_default();
    let style = ctx.global_style();
    let font = egui::TextStyle::Body.resolve(&style);
    let text = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text, font, style.visuals.text_color()));
    let size = egui::vec2(
        text.size().x.max(SPINNER_SIZE),
        SPINNER_SIZE + space::SMALL + text.size().y,
    );
    let corner = view.right_bottom() - egui::Vec2::splat(2.0 * MARGIN);
    // This is not an `egui::Area`. That is invisible in its first frame, and in the wrong place for a
    // frame whenever the text changes, because it uses the size from the frame before.
    let mut ui = egui::Ui::new(
        ctx.clone(),
        id,
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::new(egui::Order::Middle, id))
            .max_rect(egui::Rect::from_min_max(corner - size, corner))
            .layout(egui::Layout::top_down(egui::Align::Max)),
    );
    ui.multiply_opacity(opacity);
    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
    spinner(&mut ui);
    ui.add_space(space::SMALL);
    ui.add(egui::Label::new(text).selectable(false));
}

/// What to tell the user about `work`.
fn describe(work: &Work, name: impl Fn(usize) -> Option<String>) -> String {
    match work {
        Work::PreparingMesh => "Reading the mesh…".into(),
        Work::Compiling { steps } => match steps[..] {
            [] => "Compiling shaders…".into(),
            [step] => match name(step) {
                Some(name) => format!("Compiling {name}…"),
                None => "Compiling a step…".into(),
            },
            _ => format!("Compiling {} steps…", steps.len()),
        },
        Work::FittingGrid => "Making room for the model…".into(),
        Work::Voxelizing => "Turning the mesh into voxels…".into(),
        Work::RunningSteps => "Running the steps…".into(),
        Work::Checking => "Checking the result…".into(),
    }
}

/// Three quarters of a circle that turn once per second. egui's own spinner shrinks to a dot as
/// it turns.
fn spinner(ui: &mut egui::Ui) {
    const POINTS: usize = 32;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(SPINNER_SIZE), egui::Sense::hover());
    let stroke = egui::Stroke::new(2.5, ui.visuals().text_color());
    let radius = (SPINNER_SIZE - stroke.width) / 2.0;
    let turned = ui.input(|input| input.time).fract() as f32;
    let arc = (0..=POINTS).map(|point| {
        let along = 0.75 * point as f32 / POINTS as f32;
        let angle = (turned + along) * std::f32::consts::TAU;
        rect.center() + radius * egui::Vec2::angled(angle)
    });
    ui.painter().line(arc.collect(), stroke);
    ui.ctx().request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws `frames` frames, a tenth of a second apart, and returns where the last one drew
    /// something that can be seen.
    fn draw(
        ctx: &egui::Context,
        seconds: &mut f64,
        frames: u32,
        work: Option<Work>,
    ) -> Vec<egui::Rect> {
        let mut rects = Vec::new();
        for _ in 0..frames {
            *seconds += 0.1;
            let input = egui::RawInput {
                time: Some(*seconds),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                draw_progress(ui.ctx(), VIEW, work.clone(), |_| Some("Hollow".into()));
            });
            // Nothing draws the frame, so its font textures are never uploaded.
            output.textures_delta.clear();
            rects = (output.shapes.iter())
                .map(|shape| shape.shape.visual_bounding_rect())
                .filter(|rect| rect.is_positive())
                .collect();
        }
        rects
    }

    const VIEW: egui::Rect = egui::Rect {
        min: egui::pos2(100.0, 0.0),
        max: egui::pos2(500.0, 300.0),
    };

    /// It fades in while the model settles. It is inside the view, and nothing of it is left once
    /// the model has settled.
    #[test]
    fn it_is_drawn_only_while_there_is_work() {
        let (ctx, mut seconds) = (egui::Context::default(), 0.0);
        assert!(draw(&ctx, &mut seconds, 10, None).is_empty());
        let drawn = draw(&ctx, &mut seconds, 10, Some(Work::RunningSteps));
        assert!(drawn.len() >= 2, "a spinner and a text: {drawn:?}");
        assert!(
            drawn.iter().all(|rect| VIEW.contains_rect(*rect)),
            "{drawn:?}"
        );
        assert!(draw(&ctx, &mut seconds, 10, None).is_empty());
    }

    /// The spinner stays where it is when the text changes or goes away, also in the first frame.
    #[test]
    fn the_spinner_stays_in_place() {
        let (ctx, mut seconds) = (egui::Context::default(), 0.0);
        draw(&ctx, &mut seconds, 1, None);
        let mut spinner_at = |work, frames| {
            let drawn = draw(&ctx, &mut seconds, frames, work);
            // It turns, so its bounds change a little. Its right side is the text's too.
            let spinner = drawn.iter().min_by(|a, b| a.top().total_cmp(&b.top()));
            spinner
                .unwrap_or_else(|| panic!("nothing is drawn in frame {frames}"))
                .center()
        };
        let first = spinner_at(Some(Work::Compiling { steps: vec![0] }), 1);
        for (work, frames) in [
            (Some(Work::FittingGrid), 1),
            (Some(Work::Checking), 5),
            (None, 1),
        ] {
            let at = spinner_at(work.clone(), frames);
            assert!(first.distance(at) < 6.0, "{work:?}: {first} {at}");
        }
    }

    /// A browser only draws a few frames before it compiles, so there is no time to fade in.
    #[test]
    fn compiling_is_shown_without_fading_in() {
        let opacity = |work| {
            let (ctx, mut seconds) = (egui::Context::default(), 0.0);
            draw(&ctx, &mut seconds, 10, None);
            draw(&ctx, &mut seconds, 1, Some(work));
            // Asking again in the same frame does not move it on.
            ctx.animate_bool_with_time(egui::Id::new("progress"), true, FADE)
        };
        assert_eq!(opacity(Work::Compiling { steps: vec![0] }), 1.0);
        assert!(opacity(Work::RunningSteps) < 1.0);
    }

    #[test]
    fn a_step_is_called_by_its_name() {
        let says = |steps| {
            describe(&Work::Compiling { steps }, |step| {
                (step == 1).then(|| "Hollow".into())
            })
        };
        assert_eq!(says(vec![]), "Compiling shaders…");
        assert_eq!(says(vec![1]), "Compiling Hollow…");
        // The step may have been removed in the meantime.
        assert_eq!(says(vec![2]), "Compiling a step…");
        assert_eq!(says(vec![0, 1]), "Compiling 2 steps…");
    }
}
