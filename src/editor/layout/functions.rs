//! The list of the library's functions, beside the script. Typing a few letters finds a
//! function. Each is shown with what it does, how to call it, and examples.

use bevy_egui::egui;
use distill_gpu::shaders::{Function, PACKAGE, example_script, functions};

use crate::editor::{highlight, search::found, text_field::text_field};

/// The list's initial and smallest width, in logical pixels.
const WIDTH: f32 = 460.0;
const LEAST_WIDTH: f32 = 220.0;

/// The largest part of the script's width that the list may take.
const MOST_OF_SCRIPT: f32 = 0.7;

/// The space around the list's content, and around that of a card or a piece of code.
const MARGIN: i8 = 12;
const CARD_MARGIN: i8 = 10;
const CODE_MARGIN: i8 = 8;

/// The space between one thing and the next, and above the heading of a module.
const GAP: f32 = 8.0;
const HEADING_GAP: f32 = 16.0;

/// The height of a function's row, and the space at its ends and between its name and its
/// description.
const ROW_HEIGHT: f32 = 24.0;
const ROW_MARGIN: f32 = 8.0;
const COLUMN_GAP: f32 = 16.0;

/// The width of the column with the names. If a name is longer, its description starts after it.
const NAMES_WIDTH: f32 = 110.0;

/// How strongly a function's description is written, next to its name.
const ABOUT_STRENGTH: f32 = 0.85;

/// How strongly the accent colour tints the background of the function that is open or under the
/// pointer.
const TINT: f32 = 0.08;

const ROUNDING: f32 = 6.0;

const COPY_CALL: &str = "Copy call";
const COPY_EXAMPLE: &str = "Copy example";

/// The pane with the functions, while it is shown.
#[derive(Debug, Default)]
pub(in crate::editor) struct Functions {
    search: String,
    /// The function that is shown in full, as its position in [`functions`].
    open: Option<usize>,
}

/// Draws the pane on the right side of `ui`.
pub(super) fn pane(ui: &mut egui::Ui, shown: &mut Functions) {
    egui::Panel::right("functions")
        .resizable(true)
        .default_size(WIDTH)
        .size_range(LEAST_WIDTH..=(MOST_OF_SCRIPT * ui.available_width()).max(LEAST_WIDTH))
        .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(MARGIN))
        .show(ui, |ui| contents(ui, shown));
}

fn contents(ui: &mut egui::Ui, shown: &mut Functions) {
    // This has a fixed ID, and not one that depends on its position, for the same reason as the
    // script's text box.
    let search = egui::TextEdit::singleline(&mut shown.search)
        .hint_text("Search functions, such as round or hole")
        .margin(egui::Margin::symmetric(8, 5))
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
        // If there is more than one, list them to choose from.
        shown.open = match found[..] {
            [(index, _)] if searching => Some(index),
            _ => None,
        };
    }
    ui.add_space(GAP);
    let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
    scroll.show(ui, |ui| {
        if found.is_empty() {
            ui.weak("Nothing like that. Try another word.");
        }
        let mut module = "";
        for (index, function) in found {
            // Search results are ordered by how well they match, not by module.
            if !searching && function.module != module {
                if !module.is_empty() {
                    ui.add_space(HEADING_GAP);
                }
                module = function.module;
                heading(ui, module);
            }
            let open = shown.open == Some(index);
            if row(ui, function, open).clicked() {
                shown.open = (!open).then_some(index);
            }
            if open {
                card(ui, |ui| details(ui, function));
                ui.add_space(GAP);
            }
        }
    });
}

/// The colour for what should stand out: the headings, and the function that is open or under
/// the pointer.
fn accent(ui: &egui::Ui) -> egui::Color32 {
    ui.visuals().hyperlink_color
}

fn tint(ui: &egui::Ui) -> egui::Color32 {
    accent(ui).gamma_multiply(TINT)
}

/// The heading for a module, which shows where scripts import the functions below it from.
fn heading(ui: &mut egui::Ui, module: &str) {
    let text = egui::RichText::new(format!("{PACKAGE}::{module}"));
    ui.label(text.color(accent(ui)).strong());
    ui.add_space(0.5 * GAP);
}

/// A row with the name of `function` and, next to it, what it does. If it is `open`, the
/// description is below instead. The whole row can be clicked.
fn row(ui: &mut egui::Ui, function: &Function, open: bool) -> egui::Response {
    let size = egui::vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        let kind = egui::WidgetType::SelectableLabel;
        egui::WidgetInfo::selected(kind, true, open, &function.name)
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.visuals();
    let lit = open || response.hovered() || response.has_focus();
    let color = match lit {
        true => accent(ui),
        false => visuals.strong_text_color(),
    };
    // When it is open, the row is the heading of its card.
    if lit && !open {
        ui.painter().rect_filled(rect, ROUNDING, tint(ui));
    }
    let inner = rect.shrink2(egui::vec2(ROW_MARGIN, 0.0));
    let name = write(ui, inner, &function.name, color);
    if !open {
        let from = inner.min.x + name.max(NAMES_WIDTH) + COLUMN_GAP;
        let color = visuals.text_color().gamma_multiply(ABOUT_STRENGTH);
        let about = function.about.replace('`', "");
        write(ui, inner.with_min_x(from), &about, color);
    }
    response
}

/// Writes `text` on one line at the left of `rect`, cut off at its right side. Returns the width
/// of the text.
fn write(ui: &egui::Ui, rect: egui::Rect, text: &str, color: egui::Color32) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let galley = ui.painter().layout_job(job);
    let size = galley.size();
    let at = egui::pos2(rect.min.x, rect.center().y - 0.5 * size.y);
    ui.painter().galley(at, galley, color);
    size.x
}

/// Writes `text`. Parts between backticks are shown as code.
fn prose(ui: &mut egui::Ui, text: &str) {
    let style = ui.style();
    let words = egui::TextStyle::Body.resolve(style);
    let code = egui::TextStyle::Monospace.resolve(style);
    let (color, stands_out) = (ui.visuals().text_color(), accent(ui));
    let mut job = egui::text::LayoutJob::default();
    for (index, part) in text.split('`').enumerate() {
        let format = match index % 2 {
            0 => egui::TextFormat::simple(words.clone(), color),
            _ => egui::TextFormat::simple(code.clone(), stands_out),
        };
        job.append(part, 0.0, format);
    }
    ui.label(job);
}

/// Shows `contents` on a panel of its own.
fn card(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(tint(ui))
        .corner_radius(ROUNDING)
        .inner_margin(CARD_MARGIN)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = GAP;
            contents(ui);
        });
}

fn search_id() -> egui::Id {
    egui::Id::new("functions search")
}

/// Shows what `function` does and how to use it.
fn details(ui: &mut egui::Ui, function: &Function) {
    prose(ui, &function.about);
    code(ui, &function.signature());
    let call = function.call();
    let hint = format!("Copy {call}, to paste in the script. It needs no import.");
    if ui.button(COPY_CALL).on_hover_text(hint).clicked() {
        ui.ctx().copy_text(call);
    }
    for example in &function.examples {
        ui.add_space(GAP);
        ui.colored_label(accent(ui), "Example");
        code(ui, example);
        let hint = "Copy it as a whole script, with what it imports";
        if ui.button(COPY_EXAMPLE).on_hover_text(hint).clicked() {
            ui.ctx().copy_text(example_script(example));
        }
    }
}

/// Shows code to read, with the same colours as in the script.
fn code(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(ROUNDING)
        .inner_margin(CODE_MARGIN)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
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

    /// The errors above the search field come and go as the steps run.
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

    /// Draws the pane after `events`. Returns each text in it with the position of its middle,
    /// and what was copied.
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

    /// Clicks the item with the text `label`, and returns what this copies.
    fn click(ctx: &egui::Context, shown: &mut Functions, label: &str) -> Option<String> {
        // Draw a few frames first, so that everything has its size.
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
