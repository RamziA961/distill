//! Draws the pipeline window, with the object's file buttons, and the script panel, and
//! applies what is done in them.

use bevy::{
    camera::Viewport,
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use bevy_egui::{
    EguiContexts,
    egui::{self, LayerId, UiBuilder},
};
use distill_bevy::{
    Pipeline, PipelineStatus, PipelineStep, PreviewView, ScriptSource, Scripts, SdfPipeline,
    SectionView, StepError,
};

use super::{
    Editor, OpenScript, highlight, new_step, step_name,
    steps::{StepEdit, StepList},
    toolbar::{draw_legends, draw_toolbar},
};
use crate::{
    camera::marker::CameraMarkerPrimary,
    object::{FileCommand, FileRequest},
};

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
    edits: Vec<StepEdit>,
    /// Adds a step with a new script.
    add: bool,
    /// The step to preview, or `None` for the result.
    preview: Option<Option<usize>>,
    place: Option<Placement>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_panel(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    scripts: Res<Scripts>,
    mut sources: ResMut<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
    mut targets: Query<(&mut SdfPipeline, Option<&PipelineStatus>)>,
    mut pipelines: ResMut<Assets<Pipeline>>,
    window: Single<(&Window, &CursorOptions), With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<CameraMarkerPrimary>>,
    time: Res<Time<Real>>,
    mut files: MessageWriter<FileRequest>,
    mut view: ResMut<PreviewView>,
    mut section: ResMut<SectionView>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let (window, cursor) = *window;
    // With the cursor captured the mouse turns the camera, so the editor takes no input.
    let captured = cursor.grab_mode == CursorGrabMode::Locked;
    if captured && let Some(focused) = ctx.memory(|memory| memory.focused()) {
        ctx.memory_mut(|memory| memory.surrender_focus(focused));
    }
    if !captured {
        for command in shortcuts(&ctx) {
            files.write(FileRequest::new(command));
        }
    }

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
        if captured {
            ui.disable();
        }
        file_buttons(ui, target.is_some(), &mut files);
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
    });

    let contents = |ui: &mut egui::Ui| {
        if captured {
            ui.disable();
            ui.label("Shift + L releases the cursor to edit.");
        }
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
    draw_toolbar(&ctx, view_rect, captured, &mut view, &mut section);
    draw_legends(&ctx, view_rect, *view, &section);

    let target = targets.iter_mut().next().map(|(target, _)| target);
    apply(&mut editor, actions, &mut sources, &mut pipelines, target);
    fit_camera(&mut camera, window, covered);
    Ok(())
}

/// The object's file actions: what each does, its button's label and its keys.
const FILE_ACTIONS: [(FileCommand, &str, Option<egui::KeyboardShortcut>); 4] = {
    use egui::{Key, KeyboardShortcut, Modifiers};
    [
        (
            FileCommand::Open,
            "Open…",
            Some(KeyboardShortcut::new(Modifiers::COMMAND, Key::O)),
        ),
        (FileCommand::ImportMesh, "Import mesh…", None),
        (
            FileCommand::Save,
            "Save",
            Some(KeyboardShortcut::new(Modifiers::COMMAND, Key::S)),
        ),
        (
            FileCommand::SaveAs,
            "Save as…",
            Some(KeyboardShortcut::new(
                Modifiers::COMMAND.plus(Modifiers::SHIFT),
                Key::S,
            )),
        ),
    ]
};

/// The file actions' keys pressed this frame. Save as is checked before Save, whose keys it
/// includes.
fn shortcuts(ctx: &egui::Context) -> Vec<FileCommand> {
    let mut pressed = Vec::new();
    ctx.input_mut(|input| {
        for (command, _, shortcut) in FILE_ACTIONS.iter().rev() {
            if let Some(shortcut) = shortcut
                && input.consume_shortcut(shortcut)
            {
                pressed.push(*command);
            }
        }
    });
    pressed
}

/// Buttons to open, import and save the object, their keys shown on hover. Saving waits
/// for an object to be open.
fn file_buttons(ui: &mut egui::Ui, open: bool, files: &mut MessageWriter<FileRequest>) {
    ui.horizontal_wrapped(|ui| {
        for (command, label, shortcut) in FILE_ACTIONS {
            let saves = matches!(command, FileCommand::Save | FileCommand::SaveAs);
            let mut button = ui.add_enabled(open || !saves, egui::Button::new(label).small());
            if let Some(shortcut) = shortcut {
                button = button.on_hover_text(ui.ctx().format_shortcut(&shortcut));
            }
            if button.clicked() {
                files.write(FileRequest::new(command));
            }
        }
    });
    ui.separator();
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
                actions.edits.push(StepEdit::Toggle(index));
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
                    actions.edits.push(StepEdit::Remove(index));
                }
                if ui
                    .add_enabled(index < last, egui::Button::new("⬇").small())
                    .on_hover_text("Move down")
                    .clicked()
                {
                    actions.edits.push(StepEdit::Move(index, 1));
                }
                if ui
                    .add_enabled(index > 0, egui::Button::new("⬆").small())
                    .on_hover_text("Move up")
                    .clicked()
                {
                    actions.edits.push(StepEdit::Move(index, -1));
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
                    actions.preview = Some((!previewed).then_some(index));
                }
            });
        });
    }
    actions.add |= ui
        .button("+ Add step")
        .on_hover_text("A step with a new, blank script")
        .clicked();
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
            actions.edits.push(StepEdit::Rename(index, name));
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

/// Applies what was done in the window and the panel.
fn apply(
    editor: &mut Editor,
    actions: Actions,
    sources: &mut Assets<ScriptSource>,
    pipelines: &mut Assets<Pipeline>,
    target: Option<Mut<SdfPipeline>>,
) {
    if let Some(step) = actions.select {
        editor.selected = step;
    }
    if let Some(placement) = actions.place {
        editor.placement = placement;
        editor.place_pipeline_window = placement != Placement::Floating;
    }
    let Some(mut target) = target else {
        return;
    };
    let mut edits = actions.edits;
    if actions.add
        && let Some(pipeline) = pipelines.get(&target.pipeline)
    {
        edits.push(StepEdit::Add(new_step(&pipeline.steps, sources)));
    }
    let mut preview = actions.preview.unwrap_or(target.preview);
    // Only an edit marks the pipeline changed. A rename reruns nothing, as no step's key
    // changes.
    if !edits.is_empty()
        && let Some(mut pipeline) = pipelines.get_mut(&target.pipeline)
    {
        let mut list = StepList {
            steps: &mut pipeline.steps,
            selected: &mut editor.selected,
            preview: &mut preview,
        };
        for edit in edits {
            list.apply(edit);
        }
    }
    if target.preview != preview {
        target.preview = preview;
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
