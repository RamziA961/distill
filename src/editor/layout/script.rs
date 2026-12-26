//! The script editor: the selected step's script, and what is wrong with it.

use bevy::prelude::*;
use bevy_egui::egui;

use super::{Model, functions};
use crate::editor::{
    Editor, OpenScript, ScriptPlace, highlight,
    icon::Icon,
    notes::{Note, Problems},
    step_title,
    text_field::text_field,
};

/// Space between the end of a line and the note beside it, in logical pixels.
const NOTE_GAP: f32 = 24.0;

/// Space either side of the lines' numbers, in logical pixels.
const NUMBERS_GAP: f32 = 8.0;

/// The least room beside a line to write a note in, in logical pixels.
const NOTE_LEAST: f32 = 80.0;

/// Draws the editor's contents, in its panel or its window. `now` is when a script
/// typed in is edited.
pub(super) fn contents(ui: &mut egui::Ui, editor: &mut Editor, model: &Model, now: f64) {
    let Some((index, step)) = model.selected(editor) else {
        ui.weak(match model.targets.is_empty() {
            true => "Start a new object, import a mesh or open an object to begin.",
            false => "Add a step to write its script.",
        });
        return;
    };
    let runs = step.script().is_some();
    let problems = match (&editor.open, runs) {
        (Some(open), true) => problems(open, index, editor, model),
        _ => Problems::default(),
    };
    let mut show_note = false;
    ui.horizontal(|ui| {
        ui.strong(step_title(index, step, &model.asset_server));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // A page has one window.
            if !cfg!(target_family = "wasm") {
                move_button(ui, &mut editor.script);
            }
            if runs {
                functions_button(ui, &mut editor.functions);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(note) = problems.notes.first() {
                    show_note = first_note(ui, note);
                }
            });
        });
    });
    if !runs {
        ui.weak("This step is built in: it has no script to edit.");
        return;
    }
    for message in &problems.elsewhere {
        ui.colored_label(ui.visuals().error_fg_color, message);
    }
    let Some(open) = editor.open.as_mut() else {
        return;
    };
    if let Some(shown) = &mut editor.functions {
        functions::pane(ui, shown);
    }
    egui::CentralPanel::no_frame().show(ui, |ui| {
        code(ui, open, &problems.notes, show_note, now);
    });
}

/// Everything wrong with `open`, the script of step `index`, from loading it to running it.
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

/// The first of a script's notes beside its title, on one line, so it is seen when its place
/// in the script is not. Whether it was clicked, to go there.
fn first_note(ui: &mut egui::Ui, note: &Note) -> bool {
    let text = format!("{} {}", Icon::Failed.glyph(), first_line(&note.message));
    let text = egui::RichText::new(text).color(note.severity.color(ui.visuals()));
    ui.add(egui::Button::new(text).frame(false).truncate())
        .on_hover_text("Go to it in the script")
        .clicked()
}

fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or("")
}

/// Moves the editor out to a window of its own, or back.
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

/// Shows the library's functions beside the script, or hides them.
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

/// The script's text, coloured, with each of `notes` beside the line it is on. The first is
/// scrolled to if `show_note`.
fn code(ui: &mut egui::Ui, open: &mut OpenScript, notes: &[Note], show_note: bool, now: f64) {
    let id = script_id(open);
    let Some(text) = open.text.as_mut() else {
        ui.weak("Loading…");
        return;
    };
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
        // Typed in this frame, the text may be shorter than when the notes were placed.
        let text = text.as_str();
        let fits = |note: &&Note| text.get(note.span.clone()).is_some();
        let notes: Vec<_> = notes.iter().filter(fits).cloned().collect();
        let mut job = highlight::layout(ui, text, &notes);
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let lines = text.split('\n').count();
    let changed = egui::ScrollArea::vertical()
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
            draw_numbers(ui, &output, text, notes);
            let mut noted_lines = Vec::new();
            for (index, note) in notes.iter().enumerate() {
                if text.get(note.span.clone()).is_none() {
                    continue;
                }
                // One beside a line is all there is room for; the word tells the rest.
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
        .inner;
    if changed {
        open.edited_at = Some(now);
    }
}

/// The width to leave left of a script of `lines` lines for their numbers.
fn numbers_width(ui: &egui::Ui, lines: usize) -> f32 {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let digit = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
    // Room for two from the start, so the text does not move at the tenth line.
    let digits = lines.to_string().len().max(2);
    (digits as f32 * digit + 2.0 * NUMBERS_GAP)
        .ceil()
        .min(f32::from(i8::MAX))
}

/// Writes the number of each line of `text`, drawn as `output`, left of it, in the colour of
/// a note on the line if `notes` has one. A line wrapped over several rows has one number.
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
                severity.color(ui.visuals())
            });
            let place = output.galley_pos + row.pos.to_vec2() - egui::vec2(NUMBERS_GAP, 0.0);
            painter.text(place, egui::Align2::RIGHT_TOP, line, font.clone(), color);
            line += 1;
        }
        starts = row.ends_with_newline;
    }
}

/// Writes `note` after the end of its line in `text`, drawn as `output`, if it is to be
/// `beside` it and there is room, and says all of it when hovered there or where it points.
/// Gives where it points.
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
    // All of the script's box, not only what its text takes up.
    let visible = output.response.rect.intersect(ui.clip_rect());
    let mut places = vec![word];
    let end = at(note.line(text).end);
    let room = visible.right() - end.right() - 2.0 * NOTE_GAP;
    if beside && room >= NOTE_LEAST {
        let color = note.severity.color(ui.visuals());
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

/// The script's text box's id, its own rather than one from its place in the panel: the
/// errors above it come and go as the script is typed, and a text box whose id moved would
/// lose its focus and cursor.
fn script_id(open: &OpenScript) -> egui::Id {
    egui::Id::new(("script", open.handle.id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::notes::Severity;

    /// Draws one frame of the script, with an error above it or without, after `events`.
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

    /// The primary button pressed or released at `pos`.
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
        // Click in the script, as a person does before typing.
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

    /// A note is written beside its line, where it can be read in full if there is room, and
    /// is scrolled to when asked for.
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
        // It scrolls there over a few frames.
        assert!((0..5).any(|_| on_screen(false)));
    }

    /// Lines are numbered as they are in the text, one that wraps once.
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
