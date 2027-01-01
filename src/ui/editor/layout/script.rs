//! The script editor, with the script of the selected step and what is wrong with it. If a
//! module is selected, its text is here instead, to read.

use bevy::prelude::*;
use bevy_egui::egui;

use super::{Model, Selected, functions};
use crate::{
    object::{Editing, OpenScript},
    ui::{
        editor::{
            Editor, ScriptPlace, highlight,
            notes::{Note, Problems},
            step_title,
            text_field::text_field,
        },
        theme::{self, Icon},
    },
};

/// The space between the end of a line and the note next to it, in logical pixels.
const NOTE_GAP: f32 = 24.0;

/// The space on both sides of the line numbers, in logical pixels.
const NUMBERS_GAP: f32 = 8.0;

/// A note is only written next to a line if there is at least this much room, in logical pixels.
const NOTE_LEAST: f32 = 80.0;

/// Draws the content of the editor, in its panel or its window. `now` is the time to store when
/// the user edits the script.
pub(super) fn contents(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    editing: &mut Editing,
    model: &Model,
    now: f64,
) {
    let (index, step) = match model.selected(editing) {
        Some(Selected::Step(index, step)) => (index, step),
        Some(Selected::Module(name, text)) => {
            module(ui, editor, model, name, text);
            return;
        }
        None => {
            ui.weak(match model.targets.is_empty() {
                true => "Start a new object, import a mesh or open an object to begin.",
                false => "Add a step to write its script.",
            });
            return;
        }
    };
    let runs = step.script().is_some();
    let problems = match (&editing.open, runs) {
        (Some(open), true) => problems(open, index, editor, model),
        _ => Problems::default(),
    };
    let title = step_title(index, step, &model.asset_server);
    let show_note = header(ui, &title, &problems, &mut editor.script, |ui| {
        if runs {
            functions_button(ui, &mut editor.functions);
        }
    });
    if !runs {
        ui.weak("This step is built in: it has no script to edit.");
        return;
    }
    let Some(open) = editing.open.as_mut() else {
        return;
    };
    if let Some(shown) = &mut editor.functions {
        functions::pane(ui, shown);
    }
    egui::CentralPanel::no_frame().show(ui, |ui| {
        code(ui, open, &problems.notes, show_note, now);
    });
}

/// Shows the `text` of the module `name`, and what is wrong with it.
fn module(ui: &mut egui::Ui, editor: &mut Editor, model: &Model, name: &str, mut text: &str) {
    let compiled = model.compiled_modules();
    let error = compiled.and_then(|compiled| compiled.error(name));
    let problems = Problems::of(text, error, None, false);
    let show_note = header(ui, name, &problems, &mut editor.script, |ui| {
        ui.weak("Read only")
            .on_hover_text("Its values can be changed on the left, and its text by an agent");
    });
    let id = egui::Id::new(("module's text", name));
    egui::CentralPanel::no_frame().show(ui, |ui| {
        text_box(ui, id, &mut text, &problems.notes, show_note);
    });
}

/// Draws the row above the text, with its `title`, the first of its `problems` and `buttons`. The
/// problems without a place in the text come below it. Returns whether the first note was clicked,
/// to go to its place.
fn header(
    ui: &mut egui::Ui,
    title: &str,
    problems: &Problems,
    place: &mut ScriptPlace,
    buttons: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut show_note = false;
    ui.horizontal(|ui| {
        ui.strong(title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // In a browser, there is only one window.
            if !cfg!(target_family = "wasm") {
                move_button(ui, place);
            }
            buttons(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(note) = problems.notes.first() {
                    show_note = first_note(ui, note);
                }
            });
        });
    });
    for message in &problems.elsewhere {
        ui.colored_label(theme::ERROR.color, message);
    }
    show_note
}

/// Everything that is wrong with `open`, the script of the step number `index`, from loading it
/// to running it.
fn problems(open: &OpenScript, index: usize, editor: &Editor, model: &Model) -> Problems {
    let compiled = model.scripts.get(&open.handle);
    let mut problems = Problems::of(
        open.text.as_deref().unwrap_or(""),
        compiled.and_then(|compiled| compiled.error()),
        model.step_error(index),
        editor
            .warnings
            .iter()
            .any(|warning| warning.is_holes_after(index)),
    );
    let state = model.asset_server.get_load_state(open.handle.id());
    if state.is_some_and(|state| state.is_failed()) {
        let message = "The script could not be loaded; see the log.";
        problems.elsewhere.push(message.to_string());
    }
    problems
}

/// Shows the first note about a script on one line next to its title, so that it is visible even
/// if its place in the script is not. Returns whether it was clicked, to go to that place.
fn first_note(ui: &mut egui::Ui, note: &Note) -> bool {
    let text = format!("{} {}", Icon::Failed.glyph(), first_line(&note.message));
    let text = egui::RichText::new(text).color(note.severity.color());
    ui.add(egui::Button::new(text).frame(false).truncate())
        .on_hover_text("Go to it in the text")
        .clicked()
}

fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or("")
}

/// A button that moves the editor to a separate window, or back.
fn move_button(ui: &mut egui::Ui, place: &mut ScriptPlace) {
    let (icon, hint, to) = match *place {
        ScriptPlace::Window => (
            Icon::PutBack,
            "Put back in the main window",
            ScriptPlace::Panel,
        ),
        ScriptPlace::Panel | ScriptPlace::Hidden => (
            Icon::PopOut,
            "Move to a window of its own",
            ScriptPlace::Window,
        ),
    };
    let button = ui.add(egui::Button::new(icon.glyph()).small());
    if button.on_hover_text(hint).clicked() {
        *place = to;
    }
}

/// A button that shows or hides the library's functions next to the script.
fn functions_button(ui: &mut egui::Ui, shown: &mut Option<functions::Functions>) {
    let text = format!("{} Functions", Icon::Functions.glyph());
    let button = ui.add(egui::Button::selectable(shown.is_some(), text).small());
    if button
        .on_hover_text("Find what the library has for scripts to use")
        .clicked()
    {
        *shown = match shown {
            Some(_) => None,
            None => Some(default()),
        };
    }
}

/// Shows the text of the script `open` with `notes`, to edit it: see [`text_box`].
fn code(ui: &mut egui::Ui, open: &mut OpenScript, notes: &[Note], show_note: bool, now: f64) {
    let id = script_id(open);
    let Some(text) = open.text.as_mut() else {
        ui.weak("Loading…");
        return;
    };
    if text_box(ui, id, text, notes, show_note) {
        open.edited_at = Some(now);
    }
}

/// Shows `text` with colours, and each of `notes` next to its line. If `show_note` is set, scrolls
/// to the first note. The text can be edited if it is mutable, as a `String` is. Returns whether it
/// was.
fn text_box(
    ui: &mut egui::Ui,
    id: egui::Id,
    text: &mut dyn egui::TextBuffer,
    notes: &[Note],
    show_note: bool,
) -> bool {
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
        // If the user typed in this frame, the text may now be shorter than when the notes were
        // placed.
        let text = text.as_str();
        let fits = |note: &&Note| text.get(note.span.clone()).is_some();
        let notes: Vec<_> = notes.iter().filter(fits).cloned().collect();
        let mut job = highlight::layout(ui, text, &notes);
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let lines = text.as_str().split('\n').count();
    egui::ScrollArea::vertical()
        .show(ui, |ui| {
            let numbers = numbers_width(ui, lines);
            let field = egui::TextEdit::multiline(text)
                .code_editor()
                .margin(egui::Margin {
                    left: numbers as i8,
                    ..egui::Margin::symmetric(4, 2)
                })
                .desired_width(f32::INFINITY)
                .min_size(ui.available_size())
                .layouter(&mut layouter);
            let output = text_field(ui, id, field);
            let text = text.as_str();
            draw_numbers(ui, &output, text, notes);
            let mut noted_lines = Vec::new();
            for (index, note) in notes.iter().enumerate() {
                if text.get(note.span.clone()).is_none() {
                    continue;
                }
                // There is only room for one note next to a line. The others can be read by
                // pointing at the word.
                let line = note.line(text);
                let beside = !noted_lines.contains(&line.start);
                noted_lines.push(line.start);
                let place = draw_note(ui, &output, text, note, beside);
                if show_note && index == 0 {
                    ui.scroll_to_rect(place, Some(egui::Align::Center));
                }
            }
            output.response.changed()
        })
        .inner
}

/// The width to leave for the line numbers, for a script with `lines` lines.
fn numbers_width(ui: &egui::Ui, lines: usize) -> f32 {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let digit = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
    // Leave room for two digits from the start, so that the text does not move when the tenth
    // line is added.
    let digits = lines.to_string().len().max(2);
    (digits as f32 * digit + 2.0 * NUMBERS_GAP)
        .ceil()
        .min(f32::from(i8::MAX))
}

/// Writes the number of each line of `text`, which was drawn as `output`, to the left of the
/// line. If `notes` has a note on the line, the number has the note's colour. A line that wraps
/// over several rows has one number.
fn draw_numbers(
    ui: &egui::Ui,
    output: &egui::text_edit::TextEditOutput,
    text: &str,
    notes: &[Note],
) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect());
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let noted: Vec<_> = (notes.iter())
        .filter(|note| text.get(note.span.clone()).is_some())
        .map(|note| {
            (
                text[..note.span.start].matches('\n').count() + 1,
                note.severity,
            )
        })
        .collect();
    let mut line = 1;
    let mut starts = true;
    for row in &output.galley.rows {
        if starts {
            let severity = noted.iter().find(|(noted, _)| *noted == line);
            let color = severity.map_or(ui.visuals().weak_text_color(), |(_, severity)| {
                severity.color()
            });
            let place = output.galley_pos + row.pos.to_vec2() - egui::vec2(NUMBERS_GAP, 0.0);
            painter.text(place, egui::Align2::RIGHT_TOP, line, font.clone(), color);
            line += 1;
        }
        starts = row.ends_with_newline;
    }
}

/// Writes `note` after the end of its line in `text`, which was drawn as `output`. This only
/// happens if it should be `beside` the line and there is room. Pointing at the note, or at the
/// part that it is about, shows all of it. Returns where that part is.
fn draw_note(
    ui: &mut egui::Ui,
    output: &egui::text_edit::TextEditOutput,
    text: &str,
    note: &Note,
    beside: bool,
) -> egui::Rect {
    let at = |byte: usize| {
        let cursor = egui::text::CCursor::new(text[..byte].chars().count());
        let place = output.galley.pos_from_cursor(cursor);
        place.translate(output.galley_pos.to_vec2())
    };
    let word = at(note.span.start).union(at(note.span.end));
    // Use the whole area of the script, and not only the part that its text covers.
    let visible = output.response.rect.intersect(ui.clip_rect());
    let mut places = vec![word];
    let end = at(note.line(text).end);
    let room = visible.right() - end.right() - 2.0 * NOTE_GAP;
    if beside && room >= NOTE_LEAST {
        let color = note.severity.color();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let message = first_line(&note.message).to_string();
        let mut job = egui::text::LayoutJob::simple_singleline(message, font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let place = egui::Align2::LEFT_CENTER.anchor_size(
            end.right_center() + egui::vec2(NOTE_GAP, 0.0),
            galley.size(),
        );
        let painter = ui.painter().with_clip_rect(visible);
        painter.galley(place.min, galley, color);
        places.push(place);
    }
    for (part, place) in places.into_iter().enumerate() {
        let place = place.intersect(visible);
        if place.is_positive() {
            let id = output.response.id.with((note.span.start, part));
            ui.interact(place, id, egui::Sense::hover())
                .on_hover_text(&note.message);
        }
    }
    word
}

/// The ID of the script's text box. It is fixed, and does not depend on the position in the
/// panel. The errors above the text box come and go while the user types. If the ID changed with
/// them, the text box would lose its focus and its cursor.
fn script_id(open: &OpenScript) -> egui::Id {
    egui::Id::new(("script", open.handle.id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::editor::notes::Severity;

    /// Draws one frame of the script after `events`, with or without an error above it.
    fn draw(ctx: &egui::Context, open: &mut OpenScript, error: bool, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            events,
            ..default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            if error {
                ui.label("an error");
            }
            code(ui, open, &[], false, 0.0);
        });
        // Nothing draws the frame, so its font textures are never uploaded.
        output.textures_delta.clear();
    }

    /// The event for the primary button being pressed or released at `pos`.
    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: default(),
        }
    }

    #[test]
    fn the_script_keeps_its_focus_as_an_error_comes_and_goes() {
        let ctx = egui::Context::default();
        let mut open = OpenScript::new(Handle::default());
        open.take_asset_text("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }");
        // Click in the script, as a person would before typing.
        let inside = egui::pos2(100.0, 100.0);
        draw(
            &ctx,
            &mut open,
            false,
            vec![egui::Event::PointerMoved(inside)],
        );
        draw(&ctx, &mut open, false, vec![button(inside, true)]);
        draw(&ctx, &mut open, false, vec![button(inside, false)]);
        let focused = ctx.memory(|memory| memory.focused());
        assert_eq!(
            focused,
            Some(script_id(&open)),
            "the click focuses the script"
        );
        for error in [true, true, false, false] {
            draw(&ctx, &mut open, error, Vec::new());
            assert_eq!(
                ctx.memory(|memory| memory.focused()),
                focused,
                "focus lost with the error {}",
                if error { "shown" } else { "gone" }
            );
        }
    }

    /// A note is written next to its line if there is enough room to read all of it there. The
    /// editor scrolls to it when asked.
    #[test]
    fn a_note_is_beside_its_line_and_can_be_gone_to() {
        let text = format!("{}let wrong = 1;", "// a line\n".repeat(100));
        let start = text.find("wrong").unwrap();
        let note = Note {
            severity: Severity::Error,
            message: "no definition in scope for identifier".into(),
            span: start..start + 5,
        };
        let ctx = egui::Context::default();
        let mut open = OpenScript::new(Handle::default());
        open.take_asset_text(&text);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 200.0));
        let mut time = 0.0;
        let mut on_screen = |show_note: bool| {
            time += 1.0;
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                ..default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                code(ui, &mut open, std::slice::from_ref(&note), show_note, 0.0);
            });
            output.textures_delta.clear();
            output.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Text(drawn) => {
                    let seen = shape.clip_rect.contains_rect(drawn.visual_bounding_rect());
                    seen && !drawn.galley.elided && drawn.galley.text() == note.message
                }
                _ => false,
            })
        };
        on_screen(false);
        assert!(!on_screen(false), "far down the script");
        on_screen(true);
        // Scrolling there takes a few frames.
        assert!((0..5).any(|_| on_screen(false)));
    }

    /// The line numbers match the text. A line that wraps has only one.
    #[test]
    fn each_line_has_one_number() {
        let ctx = egui::Context::default();
        let mut open = OpenScript::new(Handle::default());
        open.take_asset_text(&format!("a\n{}\n\nb\n", "long ".repeat(60)));
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 400.0),
            )),
            ..default()
        };
        let mut output = ctx.run_ui(input, |ui| code(ui, &mut open, &[], false, 0.0));
        output.textures_delta.clear();
        let mut numbers: Vec<(u32, f32)> = (output.shapes.iter())
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(drawn) => Some((drawn.galley.text().parse().ok()?, drawn.pos.y)),
                _ => None,
            })
            .collect();
        numbers.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (lines, heights): (Vec<_>, Vec<_>) = numbers.into_iter().unzip();
        assert_eq!(lines, [1, 2, 3, 4, 5]);
        let gap = |line: usize| heights[line] - heights[line - 1];
        assert!(gap(2) > 2.0 * gap(1), "the second line wraps: {heights:?}");
    }
}
