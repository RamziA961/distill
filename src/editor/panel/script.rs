//! The script panel: the selected step's name and script, or what it does if it is built in,
//! and what is wrong with it.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::{Operation, PipelineStep, StepError};
use distill_gpu::ScriptError;

use super::{Actions, Model, Placement};
use crate::{
    command::Command,
    editor::{Editor, OpenScript, highlight, icon::Icon, step_name},
    operation,
};

/// Draws the panel's contents. `now` is when a script typed in is edited.
pub(super) fn contents(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    model: &Model,
    now: f64,
    actions: &mut Actions,
) {
    let selected = editor.selected;
    let step = model
        .pipeline()
        .and_then(|pipeline| pipeline.steps.get(selected));
    let Some(step) = step else {
        ui.label(if model.targets.is_empty() {
            "Import a mesh or open an object to begin."
        } else {
            "Add a step in the Pipeline window to write its script."
        });
        return;
    };
    header(ui, editor, selected, step, &model.asset_server, actions);
    let status = model.targets.iter().next().and_then(|(_, status)| status);
    let step_error = status.and_then(|status| status.step_error(selected));
    if let Some(operation) = step.operation() {
        built_in(ui, operation, step_error);
        return;
    }
    let Some(open) = editor.open.as_mut() else {
        return;
    };
    let compiled = model.scripts.get(&open.handle);
    let compile_error = compiled.and_then(|compiled| compiled.error());
    errors(ui, open, compile_error, step_error, &model.asset_server);
    ui.separator();
    let error_line = compile_error
        .and_then(|error| error.location())
        .map(|location| location.line);
    code(ui, open, error_line, now);
}

/// The selected step's name, and the placement buttons.
fn header(
    ui: &mut egui::Ui,
    editor: &Editor,
    index: usize,
    step: &PipelineStep,
    asset_server: &AssetServer,
    actions: &mut Actions,
) {
    ui.horizontal(|ui| {
        let mut name = step.name.clone().unwrap_or_default();
        if ui
            .add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text(step_name(step, asset_server))
                    .desired_width(160.0),
            )
            .on_hover_text("The step's name")
            .changed()
        {
            actions
                .commands
                .push(Command::RenameStep { step: index, name });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (placement, icon, hint) in [
                (Placement::Floating, Icon::Float, "Float as a window"),
                (Placement::Right, Icon::DockRight, "Dock on the right"),
                (Placement::Left, Icon::DockLeft, "Dock on the left"),
            ] {
                let current = editor.placement == placement;
                if ui
                    .selectable_label(current, icon.glyph())
                    .on_hover_text(hint)
                    .clicked()
                    && !current
                {
                    actions.place = Some(placement);
                }
            }
        });
    });
}

/// What a step doing `operation` does and when to use it, in place of a script, and what is
/// wrong with it.
fn built_in(ui: &mut egui::Ui, operation: Operation, error: Option<&StepError>) {
    if let Some(error) = error {
        ui.colored_label(ui.visuals().error_fg_color, error.to_string());
    }
    ui.separator();
    let about = operation::about(operation);
    ui.label(about.does);
    ui.add_space(ui.spacing().item_spacing.y);
    ui.label(about.when);
    ui.add_space(ui.spacing().item_spacing.y);
    ui.weak("This step is built in: it has no script or values to edit.");
}

/// Everything wrong with the open script, from loading it to running it.
fn errors(
    ui: &mut egui::Ui,
    open: &OpenScript,
    compile: Option<&ScriptError>,
    step: Option<&StepError>,
    asset_server: &AssetServer,
) {
    let mut shown = Vec::new();
    if asset_server
        .get_load_state(open.handle.id())
        .is_some_and(|state| state.is_failed())
    {
        shown.push("The script could not be loaded; see the log.".to_string());
    }
    if let Some(error) = compile {
        shown.push(format!("{error}"));
    }
    if let Some(error) = step {
        shown.push(format!("{error}"));
    }
    for message in shown {
        ui.colored_label(ui.visuals().error_fg_color, message);
    }
}

/// The script's text, coloured, with the line of its compile error marked.
fn code(ui: &mut egui::Ui, open: &mut OpenScript, error_line: Option<u32>, now: f64) {
    let id = script_id(open);
    let Some(text) = open.text.as_mut() else {
        ui.weak("Loading…");
        return;
    };
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
        let mut job = highlight::layout(ui, text.as_str(), error_line);
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let changed = egui::ScrollArea::vertical()
        .show(ui, |ui| {
            ui.add_sized(
                ui.available_size(),
                egui::TextEdit::multiline(text)
                    .id(id)
                    .code_editor()
                    .layouter(&mut layouter),
            )
            .changed()
        })
        .inner;
    if changed {
        open.edited_at = Some(now);
    }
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
            code(ui, open, None, 0.0);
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
}
