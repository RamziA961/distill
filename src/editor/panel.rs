//! Draws the editor panel and applies what is done in it.

use bevy::{
    asset::AssetMut,
    camera::Viewport,
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use bevy_egui::{
    EguiContexts,
    egui::{self, LayerId, UiBuilder},
};
use distill_bevy::{Pipeline, PipelineStatus, PipelineStep, Scripts, SdfPipeline, StepError};
use distill_gpu::{Parameter, ParameterType, Script};

use super::{Editor, OpenScript, display_name, highlight};
use crate::camera::marker::CameraMarkerPrimary;

/// The panel's starting width, in logical pixels.
const PANEL_WIDTH: f32 = 460.0;

/// Where the editor sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Placement {
    #[default]
    Left,
    Right,
    /// A window that can be dragged anywhere, over the scene.
    Floating,
}

/// What the panel changed this frame, applied once it is drawn.
#[derive(Default)]
struct Actions {
    pick: Option<String>,
    select: Option<usize>,
    /// New values for the selected step.
    values: Option<Vec<(String, f64)>>,
    refresh: bool,
    save: bool,
    place: Option<Placement>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_panel(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    scripts: Res<Scripts>,
    asset_server: Res<AssetServer>,
    targets: Query<(&SdfPipeline, Option<&PipelineStatus>)>,
    mut pipelines: ResMut<Assets<Pipeline>>,
    window: Single<(&Window, &CursorOptions), With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<CameraMarkerPrimary>>,
    time: Res<Time<Real>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let (window, cursor) = *window;
    // With the cursor captured the mouse turns the camera, so the panel takes no input.
    let captured = cursor.grab_mode == CursorGrabMode::Locked;
    if captured && let Some(focused) = ctx.memory(|memory| memory.focused()) {
        ctx.memory_mut(|memory| memory.surrender_focus(focused));
    }

    let target = targets.iter().next();
    let mut actions = Actions::default();
    let now = time.elapsed_secs_f64();
    let placement = editor.placement;
    let contents = |ui: &mut egui::Ui| {
        if captured {
            ui.disable();
            ui.label("Shift + L releases the cursor to edit.");
        }
        let Some((target, status)) = target else {
            ui.label("No model runs a pipeline.");
            return;
        };
        let Some(pipeline) = pipelines.get(&target.pipeline) else {
            ui.weak("Loading the pipeline…");
            pipeline_error(ui, status);
            return;
        };
        steps(ui, &editor, pipeline, status, &asset_server, &mut actions);
        pipeline_error(ui, status);
        let Some(step) = pipeline.steps.get(editor.selected) else {
            ui.label("The pipeline has no steps.");
            return;
        };
        ui.separator();
        header(ui, &editor, &mut actions);
        let Some(handle) = editor.open.as_ref().map(|open| open.handle.clone()) else {
            return;
        };
        let compiled = scripts.get(&handle);
        let compile_error = compiled.and_then(|c| c.error());
        let step_error = status.and_then(|status| status.step_error(editor.selected));
        errors(ui, &editor, compile_error, step_error, &asset_server);
        if let Some(compiled) = compiled.and_then(|c| c.script()) {
            actions.values = parameters(ui, compiled, &step.values);
        }
        ui.separator();
        let error_line = compile_error
            .and_then(|error| error.location())
            .map(|location| location.line);
        // Only while the editor has the keyboard, as the app's keys have it otherwise; and
        // before the code takes the keys.
        if ui.ctx().egui_wants_keyboard_input() {
            actions.save |=
                ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
        }
        if let Some(open) = editor.open.as_mut() {
            code(ui, open, error_line, now);
        }
    };

    // The width the editor covers on the left or right of the window.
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

    let pipeline = target.and_then(|(target, _)| pipelines.get_mut(&target.pipeline));
    apply(&mut editor, actions, &asset_server, pipeline);
    fit_camera(&mut camera, window, covered);
    Ok(())
}

/// The pipeline's steps, in order; selecting one opens its script.
fn steps(
    ui: &mut egui::Ui,
    editor: &Editor,
    pipeline: &Pipeline,
    status: Option<&PipelineStatus>,
    asset_server: &AssetServer,
    actions: &mut Actions,
) {
    ui.strong("Steps");
    // Opening another step's script drops the open one, so its edits must be saved first.
    let unsaved = editor.open.as_ref().is_some_and(OpenScript::unsaved);
    ui.add_enabled_ui(!unsaved, |ui| {
        for (index, step) in pipeline.steps.iter().enumerate() {
            let selected = index == editor.selected;
            let label = step_label(index, step, asset_server);
            let failed = status.is_some_and(|status| status.step_error(index).is_some());
            let text = match (step.enabled, failed) {
                (false, _) => egui::RichText::new(format!("{label} (off)")).weak(),
                (true, true) => {
                    egui::RichText::new(format!("{label} ⚠")).color(ui.visuals().error_fg_color)
                }
                (true, false) => egui::RichText::new(label),
            };
            if ui
                .selectable_label(selected, text)
                .on_disabled_hover_text("Save the script before opening another step")
                .clicked()
                && !selected
            {
                actions.select = Some(index);
            }
        }
    });
}

/// "2. ripple": the step's number from 1 and its script's name.
fn step_label(index: usize, step: &PipelineStep, asset_server: &AssetServer) -> String {
    let path = asset_server.get_path(step.script.id());
    let name = path.as_ref().map_or("(unnamed)", |path| {
        let path = path.path().to_str().unwrap_or("(unnamed)");
        display_name(path)
    });
    format!("{}. {name}", index + 1)
}

fn pipeline_error(ui: &mut egui::Ui, status: Option<&PipelineStatus>) {
    if let Some(error) = status.and_then(PipelineStatus::error) {
        ui.colored_label(ui.visuals().error_fg_color, error.to_string());
    }
}

/// The selected step's script picker and the save button.
fn header(ui: &mut egui::Ui, editor: &Editor, actions: &mut Actions) {
    let open = editor.open.as_ref();
    let current = open
        .and_then(|open| open.path.as_deref())
        .map_or("(unnamed)", display_name);
    let unsaved = open.is_some_and(OpenScript::unsaved);
    ui.horizontal(|ui| {
        // Picking another script drops the open one, so its edits must be saved first.
        ui.add_enabled_ui(!unsaved, |ui| {
            egui::ComboBox::from_id_salt("script")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for path in &editor.available {
                        let selected = open.and_then(|open| open.path.as_ref()) == Some(path);
                        if ui.selectable_label(selected, display_name(path)).clicked() && !selected
                        {
                            actions.pick = Some(path.clone());
                        }
                    }
                })
                .response
                .on_disabled_hover_text("Save the script before picking another");
        });
        actions.refresh |= ui
            .button("⟳")
            .on_hover_text("Look for new scripts")
            .clicked();
        let can_save = unsaved && open.is_some_and(|open| open.path.is_some());
        actions.save |= ui
            .add_enabled(can_save, egui::Button::new("Save"))
            .on_hover_text("Ctrl + S")
            .clicked();
        if unsaved {
            ui.weak("unsaved");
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
    editor: &Editor,
    compile: Option<&distill_gpu::ScriptError>,
    step: Option<&StepError>,
    asset_server: &AssetServer,
) {
    let Some(open) = editor.open.as_ref() else {
        return;
    };
    let mut shown = Vec::new();
    if asset_server
        .get_load_state(open.handle.id())
        .is_some_and(|state| state.is_failed())
    {
        shown.push("The script could not be loaded; see the log.".to_string());
    }
    shown.extend(editor.list_error.clone());
    shown.extend(open.save_error.clone());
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

/// A control per parameter of `script`, showing `current`; gives the new values if they
/// changed.
fn parameters(
    ui: &mut egui::Ui,
    script: &Script,
    current: &[(String, f64)],
) -> Option<Vec<(String, f64)>> {
    if script.parameters().is_empty() {
        return None;
    }
    let mut values = current.to_vec();
    // Values for parameters the script no longer has would stop it running.
    values.retain(|(name, _)| script.parameters().iter().any(|p| p.name == *name));
    egui::Grid::new("parameters")
        .num_columns(3)
        .striped(true)
        .show(ui, |ui| {
            for parameter in script.parameters() {
                // A value the step sets wins over the script's default, so editing the
                // default in the script changes nothing until it is reset.
                let set = values.iter().any(|(name, _)| *name == parameter.name);
                let name = if set {
                    egui::RichText::new(&parameter.name).strong()
                } else {
                    egui::RichText::new(&parameter.name)
                };
                let hint = parameter_hint(parameter);
                let hint = if set {
                    format!("{hint}; set by this step")
                } else {
                    format!("{hint}; the script's default")
                };
                ui.label(name).on_hover_text(hint);
                if let Some(value) = parameter_control(ui, parameter, &values) {
                    match values.iter_mut().find(|(name, _)| *name == parameter.name) {
                        Some((_, old)) => *old = value,
                        None => values.push((parameter.name.clone(), value)),
                    }
                }
                if ui
                    .add_visible(set, egui::Button::new("↺").small())
                    .on_hover_text("Use the script's default")
                    .clicked()
                {
                    values.retain(|(name, _)| *name != parameter.name);
                }
                ui.end_row();
            }
        });
    if ui
        .add_enabled(!values.is_empty(), egui::Button::new("All defaults"))
        .clicked()
    {
        values.clear();
    }
    (values != current).then_some(values)
}

fn parameter_hint(parameter: &Parameter) -> String {
    match parameter.default {
        Some(default) => format!("{}, default {default}", parameter.ty),
        None => format!("{}, no default", parameter.ty),
    }
}

/// Draws the control for `parameter` and gives its new value if it changed.
fn parameter_control(
    ui: &mut egui::Ui,
    parameter: &Parameter,
    values: &[(String, f64)],
) -> Option<f64> {
    let current = values
        .iter()
        .find(|(name, _)| *name == parameter.name)
        .map(|(_, value)| *value)
        .or(parameter.default)
        .unwrap_or(0.0);
    match parameter.ty {
        ParameterType::F32 => {
            let mut value = current as f32;
            ui.add(egui::DragValue::new(&mut value).speed(0.01))
                .changed()
                .then_some(f64::from(value))
        }
        ParameterType::I32 => {
            let mut value = current as i32;
            ui.add(egui::DragValue::new(&mut value).speed(0.1))
                .changed()
                .then_some(f64::from(value))
        }
        ParameterType::U32 => {
            let mut value = current as u32;
            ui.add(egui::DragValue::new(&mut value).speed(0.1))
                .changed()
                .then_some(f64::from(value))
        }
        ParameterType::Bool => {
            let mut value = current != 0.0;
            ui.checkbox(&mut value, "")
                .changed()
                .then_some(if value { 1.0 } else { 0.0 })
        }
    }
}

/// Applies what was picked or pressed in the panel.
fn apply(
    editor: &mut Editor,
    actions: Actions,
    asset_server: &AssetServer,
    pipeline: Option<AssetMut<Pipeline>>,
) {
    if let Some(step) = actions.select {
        editor.selected = step;
    }
    if actions.refresh {
        editor.refresh_list();
    }
    if let Some(placement) = actions.place {
        editor.placement = placement;
    }
    if actions.save {
        let assets = editor.assets.clone();
        if let Some(open) = editor.open.as_mut() {
            open.save(&assets);
        }
    }
    let Some(mut pipeline) = pipeline else {
        return;
    };
    let selected = editor.selected;
    if let Some(path) = actions.pick
        && let Some(step) = pipeline.steps.get_mut(selected)
    {
        // Values belong to the script they were set for.
        *step = PipelineStep::new(asset_server.load(path));
    } else if let Some(values) = actions.values
        && let Some(step) = pipeline.steps.get_mut(selected)
    {
        step.values = values;
    }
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
