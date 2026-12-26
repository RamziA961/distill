//! The library's functions beside the script: found by typing a few letters of what is
//! wanted, each with what it does, how to call it and examples.

use bevy_egui::egui;
use distill_gpu::shaders::{Function, PACKAGE, example_script, functions};

use crate::editor::{highlight, search::found, text_field::text_field};

/// Its starting and least widths, in logical pixels.
const WIDTH: f32 = 340.0;
const LEAST_WIDTH: f32 = 220.0;

/// The most of the script's width it takes.
const MOST_OF_SCRIPT: f32 = 0.7;

const COPY_CALL: &str = "Copy call";
const COPY_EXAMPLE: &str = "Copy example";

/// The functions' pane, while it is shown.
#[derive(Debug, Default)]
pub(in crate::editor) struct Functions {
    search: String,
    /// The one shown in full, by where it is in [`functions`].
    open: Option<usize>,
}

/// Draws the pane at the right of `ui`.
pub(super) fn pane(ui: &mut egui::Ui, shown: &mut Functions) {
    egui::Panel::right("functions")
        .resizable(true)
        .default_size(WIDTH)
        .size_range(LEAST_WIDTH..=(MOST_OF_SCRIPT * ui.available_width()).max(LEAST_WIDTH))
        .show(ui, |ui| contents(ui, shown));
}

fn contents(ui: &mut egui::Ui, shown: &mut Functions) {
    // Its own id rather than one from its place, as the script's is, for the same reason.
    let search = egui::TextEdit::singleline(&mut shown.search)
        .hint_text("Search functions, such as round or hole")
        .desired_width(f32::INFINITY);
    let searched = text_field(ui, search_id(), search).response.changed();
    let searching = !shown.search.trim().is_empty();
    let found = found(
        functions().iter().enumerate(),
        &shown.search,
        |(_, function)| function.path(),
        |(_, function)| format!("{} {}", function.about, function.examples.join(" ")),
    );
    if searched {
        // More than one are listed, to choose from.
        shown.open = match found[..] {
            [(index, _)] if searching => Some(index),
            _ => None,
        };
    }
    let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
    scroll.show(ui, |ui| {
        if found.is_empty() {
            ui.weak("Nothing like that. Try another word.");
        }
        let mut module = "";
        for (index, function) in found {
            // Found, they are in order of how well they fit.
            if !searching && function.module != module {
                module = function.module;
                ui.weak(format!("{PACKAGE}::{module}"));
            }
            let open = shown.open == Some(index);
            ui.horizontal(|ui| {
                if ui.selectable_label(open, &function.name).clicked() {
                    shown.open = (!open).then_some(index);
                }
                if !open {
                    let about = egui::RichText::new(&function.about).weak();
                    ui.add(egui::Label::new(about).truncate());
                }
            });
            if open {
                ui.indent(index, |ui| details(ui, function));
            }
        }
    });
}

fn search_id() -> egui::Id {
    egui::Id::new("functions search")
}

/// What `function` does and how to use it.
fn details(ui: &mut egui::Ui, function: &Function) {
    code(ui, &function.signature());
    ui.label(&function.about);
    let call = function.call();
    let hint = format!("Copy {call}, to paste in the script. It needs no import.");
    if ui.button(COPY_CALL).on_hover_text(hint).clicked() {
        ui.ctx().copy_text(call);
    }
    for example in &function.examples {
        ui.add_space(4.0);
        code(ui, example);
        let hint = "Copy it as a whole script, with what it imports";
        if ui.button(COPY_EXAMPLE).on_hover_text(hint).clicked() {
            ui.ctx().copy_text(example_script(example));
        }
    }
}

/// Code to read, coloured as in the script.
fn code(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(4.0)
        .show(ui, |ui| {
            let mut job = highlight::layout(ui, text, &[]);
            job.wrap.max_width = ui.available_width();
            ui.label(job);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_or_a_path_finds_its_functions() {
        let ctx = egui::Context::default();
        let listed = |search: &str| -> Vec<String> {
            let mut shown = Functions {
                search: search.to_string(),
                open: None,
            };
            let (written, _) = draw(&ctx, &mut shown, Vec::new());
            let is_name = |text: &String| functions().iter().any(|f| f.name == *text);
            let written = written.into_iter().map(|(text, _)| text);
            written.filter(is_name).collect()
        };
        assert_eq!(listed("distill::sdf::sphere")[0], "sphere");
        let patterns = listed("pattern");
        for name in ["wood", "knurl", "weave"] {
            assert!(patterns.iter().any(|found| found == name), "{patterns:?}");
        }
    }

    /// Errors above it come and go as the steps run.
    #[test]
    fn the_search_keeps_its_focus_as_an_error_comes_and_goes() {
        let ctx = egui::Context::default();
        let mut shown = Functions::default();
        let mut frame = |error: bool| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                if error {
                    ui.label("an error");
                }
                pane(ui, &mut shown);
            });
            output.textures_delta.clear();
        };
        frame(false);
        ctx.memory_mut(|memory| memory.request_focus(search_id()));
        for error in [false, true, true, false, false] {
            frame(error);
            let focused = ctx.memory(|memory| memory.focused());
            assert_eq!(focused, Some(search_id()), "with the error {error}");
        }
    }

    /// Draws the pane after `events`. Gives what is written in it, each with its middle, and
    /// what was copied.
    fn draw(
        ctx: &egui::Context,
        shown: &mut Functions,
        events: Vec<egui::Event>,
    ) -> (Vec<(String, egui::Pos2)>, Option<String>) {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| pane(ui, shown));
        // Nothing draws the frame, so its font textures are never uploaded.
        output.textures_delta.clear();
        let written = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => {
                let middle = text.visual_bounding_rect().center();
                Some((text.galley.text().to_string(), middle))
            }
            _ => None,
        });
        let copied = (output.platform_output.commands.iter()).find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
        (written.collect(), copied)
    }

    /// Clicks what is called `label`, and gives what that copies.
    fn click(ctx: &egui::Context, shown: &mut Functions, label: &str) -> Option<String> {
        // Once for each to take its size.
        draw(ctx, shown, Vec::new());
        let (written, _) = draw(ctx, shown, Vec::new());
        let at = written.iter().find(|(text, _)| text == label);
        let pos = at.unwrap_or_else(|| panic!("no {label} in {written:?}")).1;
        draw(ctx, shown, vec![egui::Event::PointerMoved(pos)]);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(ctx, shown, vec![button(true)]);
        draw(ctx, shown, vec![button(false)]).1
    }

    #[test]
    fn a_function_opened_has_its_call_and_example_to_copy() {
        let ctx = egui::Context::default();
        let mut shown = Functions::default();
        assert_eq!(click(&ctx, &mut shown, "sphere"), None);
        assert_eq!(
            click(&ctx, &mut shown, COPY_CALL).as_deref(),
            Some("distill::sdf::sphere(p, r)")
        );
        let example = click(&ctx, &mut shown, COPY_EXAMPLE).expect("it is copied");
        assert!(example.starts_with("import distill::sdf::"), "{example}");
        distill_gpu::Script::compile(&example).unwrap_or_else(|e| panic!("{e}"));

        click(&ctx, &mut shown, "sphere");
        let (written, _) = draw(&ctx, &mut shown, Vec::new());
        assert!(!written.iter().any(|(text, _)| text == COPY_CALL), "shut");
    }
}
