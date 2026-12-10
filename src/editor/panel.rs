//! Draws the pipeline window, with the object's file and export buttons, and the script
//! panel, and applies what is done in them.

use bevy::{camera::Viewport, prelude::*, window::PrimaryWindow};
use bevy_egui::{
    EguiContexts,
    egui::{self, LayerId, UiBuilder},
};
use distill_bevy::{
    Pipeline, PipelineStatus, PipelineStep, PreviewView, Scripts, SdfPipeline, SectionView,
    StepError, ThinWalls,
};
use distill_protocol::SliceKind;

use super::{
    Editor, OpenScript, highlight, step_name,
    toolbar::{draw_legends, draw_toolbar},
};
use crate::{
    camera::marker::CameraMarkerPrimary,
    command::{Command, RunCommand},
    keymap::Action,
    object::{Actor, History},
    output::PickedSliceKind,
};

/// How tall the list of changes grows before it scrolls, in logical pixels.
const HISTORY_HEIGHT: f32 = 160.0;

/// The script panel's starting width, in logical pixels.
const PANEL_WIDTH: f32 = 460.0;

/// The pipeline window's starting width, in logical pixels.
const PIPELINE_WIDTH: f32 = 240.0;

/// Where the script panel sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Placement {
    #[default]
    Left,
    Right,
    /// A window that can be dragged anywhere, over the scene.
    Floating,
}

/// What was done in the window and the panel this frame, applied once they are drawn.
#[derive(Default)]
struct Actions {
    select: Option<usize>,
    /// Edits to the pipeline, sent as commands.
    commands: Vec<Command>,
    place: Option<Placement>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_panel(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    scripts: Res<Scripts>,
    asset_server: Res<AssetServer>,
    targets: Query<(&SdfPipeline, Option<&PipelineStatus>)>,
    pipelines: Res<Assets<Pipeline>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<CameraMarkerPrimary>>,
    time: Res<Time<Real>>,
    mut requests: MessageWriter<Action>,
    mut commands: MessageWriter<RunCommand>,
    mut slice_kind: ResMut<PickedSliceKind>,
    (mut view, mut thin): (ResMut<PreviewView>, ResMut<ThinWalls>),
    mut section: ResMut<SectionView>,
    mut measure: ResMut<super::measure::Measure>,
    (totals, history): (Res<super::measure::ModelTotals>, Res<History>),
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let target = targets.iter().next();
    let pipeline = target.and_then(|(target, _)| pipelines.get(&target.pipeline));
    let mut actions = Actions::default();
    let now = time.elapsed_secs_f64();
    let placement = editor.placement;

    // On the side away from a docked script panel.
    let viewport = ctx.viewport_rect();
    let pipeline_pos = if placement == Placement::Right {
        egui::pos2(16.0, 16.0)
    } else {
        egui::pos2(viewport.right() - PIPELINE_WIDTH - 16.0, 16.0)
    };
    let mut pipeline_window = egui::Window::new("Pipeline")
        .default_width(PIPELINE_WIDTH)
        .default_pos(pipeline_pos)
        .resizable(true);
    if std::mem::take(&mut editor.place_pipeline_window) {
        pipeline_window = pipeline_window.current_pos(pipeline_pos);
    }
    pipeline_window.show(&ctx, |ui| {
        file_buttons(ui, target.is_some(), &mut requests);
        export_buttons(ui, target.is_some(), &mut slice_kind, &mut requests);
        let Some((target, status)) = target else {
            ui.label("Import a mesh or open an object to begin.");
            return;
        };
        match pipeline {
            Some(pipeline) => steps(
                ui,
                &editor,
                target,
                pipeline,
                status,
                &asset_server,
                &mut actions,
            ),
            None => {
                ui.weak("Loading the pipeline…");
            }
        }
        pipeline_error(ui, status);
        changes(ui, &history, &mut requests, &mut actions);
    });

    let contents = |ui: &mut egui::Ui| {
        let status = target.and_then(|(_, status)| status);
        let selected = editor.selected;
        let Some(step) = pipeline.and_then(|pipeline| pipeline.steps.get(selected)) else {
            ui.label(if target.is_some() {
                "Add a step in the Pipeline window to write its script."
            } else {
                "Import a mesh or open an object to begin."
            });
            return;
        };
        header(ui, &editor, selected, step, &asset_server, &mut actions);
        let Some(open) = editor.open.as_mut() else {
            return;
        };
        let compile_error = scripts.get(&open.handle).and_then(|c| c.error());
        let step_error = status.and_then(|status| status.step_error(selected));
        errors(ui, open, compile_error, step_error, &asset_server);
        ui.separator();
        let error_line = compile_error
            .and_then(|error| error.location())
            .map(|location| location.line);
        code(ui, open, error_line, now);
    };

    // The width the script panel covers on the left or right of the window.
    let covered = match placement {
        Placement::Left | Placement::Right => {
            let mut root = egui::Ui::new(
                ctx.clone(),
                "root".into(),
                UiBuilder::new()
                    .layer_id(LayerId::background())
                    .max_rect(ctx.viewport_rect()),
            );
            let panel = if placement == Placement::Left {
                egui::Panel::left("script_editor_left")
            } else {
                egui::Panel::right("script_editor_right")
            };
            let width = panel
                .resizable(true)
                .default_size(PANEL_WIDTH)
                .show(&mut root, contents)
                .response
                .rect
                .width();
            Some((placement, width))
        }
        Placement::Floating => {
            egui::Window::new("Script")
                .default_size([PANEL_WIDTH, 600.0])
                .resizable(true)
                .show(&ctx, contents);
            None
        }
    };

    // The toolbar is centred over the 3D view, beside a docked panel.
    let mut view_rect = ctx.viewport_rect();
    match covered {
        Some((Placement::Left, width)) => view_rect.min.x += width,
        Some((_, width)) => view_rect.max.x -= width,
        None => {}
    }
    draw_toolbar(
        &ctx,
        view_rect,
        &mut view,
        &mut thin,
        &mut section,
        &mut measure,
        &mut requests,
    );
    draw_legends(&ctx, view_rect, *view, &section, &thin, &totals);

    apply(&mut editor, actions, &mut commands);
    fit_camera(&mut camera, &window, covered);
    Ok(())
}

/// Buttons to open, import and save the object, their keys shown on hover. Saving waits
/// for an object to be open.
fn file_buttons(ui: &mut egui::Ui, open: bool, requests: &mut MessageWriter<Action>) {
    ui.horizontal_wrapped(|ui| {
        for action in [
            Action::Open,
            Action::ImportMesh,
            Action::Save,
            Action::SaveAs,
        ] {
            let saves = matches!(action, Action::Save | Action::SaveAs);
            action_button(ui, action, open || !saves, requests);
        }
    });
    ui.separator();
}

/// Buttons to export the object as a mesh or as PNG slices, with what the slices show.
/// Both wait for an object to be open.
fn export_buttons(
    ui: &mut egui::Ui,
    open: bool,
    slice_kind: &mut ResMut<PickedSliceKind>,
    requests: &mut MessageWriter<Action>,
) {
    ui.horizontal_wrapped(|ui| {
        action_button(ui, Action::ExportMesh, open, requests);
        action_button(ui, Action::ExportSlices, open, requests);
        let mut picked = slice_kind.0;
        egui::ComboBox::from_id_salt("slice type")
            .selected_text(picked.name())
            .show_ui(ui, |ui| {
                for kind in SliceKind::ALL {
                    ui.selectable_value(&mut picked, kind, kind.name());
                }
            })
            .response
            .on_hover_text("What the slices show");
        if picked != slice_kind.0 {
            slice_kind.0 = picked;
        }
    });
    ui.separator();
}

/// A small button that sends `action`, named by it and with its keys on hover.
fn action_button(
    ui: &mut egui::Ui,
    action: Action,
    enabled: bool,
    requests: &mut MessageWriter<Action>,
) {
    let button = ui
        .add_enabled(enabled, egui::Button::new(action.name()).small())
        .on_hover_text(action.hint());
    if button.clicked() {
        requests.write(action);
    }
}

/// Undo and redo, naming the change each would make, and the list of changes, newest first,
/// each marked when an agent made it. Clicking one undoes or redoes the changes after it, or
/// up to it, so the steps are as it left them.
fn changes(
    ui: &mut egui::Ui,
    history: &History,
    requests: &mut MessageWriter<Action>,
    actions: &mut Actions,
) {
    ui.separator();
    ui.horizontal(|ui| {
        for (action, entry) in [
            (Action::Undo, history.to_undo()),
            (Action::Redo, history.to_redo()),
        ] {
            let keys = action
                .keys()
                .map(|keys| format!(" ({keys})"))
                .unwrap_or_default();
            let hint = match entry {
                Some(entry) => format!("{}: {}{keys}", action.name(), entry.change),
                None => format!("Nothing to {}", action.name().to_lowercase()),
            };
            let button = ui
                .add_enabled(entry.is_some(), egui::Button::new(action.name()).small())
                .on_hover_text(hint);
            if button.clicked() {
                requests.write(action);
            }
        }
    });
    let count = history.entries().count();
    if count == 0 {
        return;
    }
    let done = history.entries().filter(|(_, done)| *done).count();
    egui::CollapsingHeader::new(format!("History ({count})"))
        .id_salt("history")
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(HISTORY_HEIGHT)
                .show(ui, |ui| {
                    for (index, (entry, in_effect)) in history.entries().enumerate().rev() {
                        let mut text = egui::RichText::new(&entry.change);
                        if !in_effect {
                            text = text.weak().strikethrough();
                        }
                        let latest = index + 1 == done;
                        ui.horizontal(|ui| {
                            if entry.by == Actor::Agent {
                                ui.weak("agent");
                            }
                            let row = ui
                                .selectable_label(latest, text)
                                .on_hover_text("Go back or forward to just after this change");
                            if row.clicked() {
                                let (command, times) = if index + 1 < done {
                                    (Command::Undo, done - index - 1)
                                } else {
                                    (Command::Redo, index + 1 - done)
                                };
                                actions.commands.extend(std::iter::repeat_n(command, times));
                            }
                        });
                    }
                });
        });
}

/// The pipeline's steps, in order, each with its switch, preview, moves and removal; and a
/// button to add one.
fn steps(
    ui: &mut egui::Ui,
    editor: &Editor,
    target: &SdfPipeline,
    pipeline: &Pipeline,
    status: Option<&PipelineStatus>,
    asset_server: &AssetServer,
    actions: &mut Actions,
) {
    if pipeline.steps.is_empty() {
        ui.weak("No steps: the model is shown as voxelized.");
    }
    let last = pipeline.steps.len().saturating_sub(1);
    for (index, step) in pipeline.steps.iter().enumerate() {
        ui.horizontal(|ui| {
            let mut enabled = step.enabled;
            if ui
                .checkbox(&mut enabled, "")
                .on_hover_text("Run this step; when off, it passes its input through")
                .changed()
            {
                actions.commands.push(Command::SetEnabled {
                    step: index,
                    enabled,
                });
            }
            let selected = index == editor.selected;
            if ui
                .selectable_label(selected, step_text(ui, index, step, status, asset_server))
                .on_hover_text("Edit this step's script")
                .clicked()
                && !selected
            {
                actions.select = Some(index);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("🗑")
                    .on_hover_text("Remove this step")
                    .clicked()
                {
                    actions.commands.push(Command::RemoveStep { step: index });
                }
                if ui
                    .add_enabled(index < last, egui::Button::new("⬇").small())
                    .on_hover_text("Move down")
                    .clicked()
                {
                    actions.commands.push(Command::MoveStep {
                        step: index,
                        to: index + 1,
                    });
                }
                if ui
                    .add_enabled(index > 0, egui::Button::new("⬆").small())
                    .on_hover_text("Move up")
                    .clicked()
                {
                    actions.commands.push(Command::MoveStep {
                        step: index,
                        to: index - 1,
                    });
                }
                let previewed = target.preview == Some(index);
                if ui
                    .selectable_label(previewed, "👁")
                    .on_hover_text(if previewed {
                        "Show the result again"
                    } else {
                        "Show the model as this step leaves it"
                    })
                    .clicked()
                {
                    actions.commands.push(Command::Preview {
                        step: (!previewed).then_some(index),
                    });
                }
            });
        });
    }
    if ui
        .button("+ Add step")
        .on_hover_text("A step with a new, blank script")
        .clicked()
    {
        actions.commands.push(Command::AddStep {
            name: None,
            script: None,
        });
    }
}

/// "2. ripple", marked when the step is off or failing.
fn step_text(
    ui: &egui::Ui,
    index: usize,
    step: &PipelineStep,
    status: Option<&PipelineStatus>,
    asset_server: &AssetServer,
) -> egui::RichText {
    let label = format!("{}. {}", index + 1, step_name(step, asset_server));
    let failed = status.is_some_and(|status| status.step_error(index).is_some());
    match (step.enabled, failed) {
        (false, _) => egui::RichText::new(label).weak(),
        (true, true) => {
            egui::RichText::new(format!("{label} ⚠")).color(ui.visuals().error_fg_color)
        }
        (true, false) => egui::RichText::new(label),
    }
}

fn pipeline_error(ui: &mut egui::Ui, status: Option<&PipelineStatus>) {
    if let Some(error) = status.and_then(PipelineStatus::error) {
        ui.colored_label(ui.visuals().error_fg_color, error.to_string());
    }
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
            for (placement, label, hint) in [
                (Placement::Floating, "⧉", "Float as a window"),
                (Placement::Right, "▶", "Dock on the right"),
                (Placement::Left, "◀", "Dock on the left"),
            ] {
                let current = editor.placement == placement;
                if ui
                    .selectable_label(current, label)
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

/// Everything wrong with the open script, from loading it to running it.
fn errors(
    ui: &mut egui::Ui,
    open: &OpenScript,
    compile: Option<&distill_gpu::ScriptError>,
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

/// Applies what was done in the window and the panel to the editor, and sends the edits
/// to the pipeline.
fn apply(editor: &mut Editor, actions: Actions, commands: &mut MessageWriter<RunCommand>) {
    if let Some(step) = actions.select {
        editor.selected = step;
    }
    if let Some(placement) = actions.place {
        editor.placement = placement;
        editor.place_pipeline_window = placement != Placement::Floating;
    }
    commands.write_batch(actions.commands.into_iter().map(RunCommand));
}

/// Keeps the 3D view beside a docked editor, or on the whole window under a floating one.
fn fit_camera(camera: &mut Camera, window: &Window, covered: Option<(Placement, f32)>) {
    let size = window.physical_size();
    let viewport = covered.map(|(side, width)| {
        let width = ((width * window.scale_factor()) as u32).min(size.x.saturating_sub(1));
        let left = if side == Placement::Left { width } else { 0 };
        Viewport {
            physical_position: UVec2::new(left, 0),
            physical_size: UVec2::new(size.x - width, size.y.max(1)),
            ..default()
        }
    });
    let unchanged = match (&camera.viewport, &viewport) {
        (Some(old), Some(new)) => {
            old.physical_position == new.physical_position && old.physical_size == new.physical_size
        }
        (None, None) => true,
        _ => false,
    };
    if !unchanged {
        camera.viewport = viewport;
    }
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
