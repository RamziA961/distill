//! Draws the pipeline window and the script panel, beside the 3D view with its toolbar and
//! key, and applies what is done in them.

use bevy::{camera::Viewport, ecs::system::SystemParam, prelude::*, window::PrimaryWindow};
use bevy_egui::{
    EguiContexts,
    egui::{self, LayerId, UiBuilder},
};
use distill_bevy::{Pipeline, PipelineStatus, Scripts, SdfPipeline};

use super::{
    Editor,
    legends::{draw_empty, draw_legends, draw_spinner},
    toolbar::{Shown, draw_toolbar},
};
use crate::{
    camera::MainCamera,
    command::{Command, RunCommand},
    keymap::Action,
    object::{History, OpenObject},
    output::PickedSliceKind,
};

mod history;
mod pipeline;
mod script;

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

/// The open object's pipeline and its scripts.
#[derive(SystemParam)]
pub(super) struct Model<'w, 's> {
    targets: Query<'w, 's, (&'static SdfPipeline, Option<&'static PipelineStatus>)>,
    object: Option<Res<'w, OpenObject>>,
    pipelines: Res<'w, Assets<Pipeline>>,
    scripts: Res<'w, Scripts>,
    asset_server: Res<'w, AssetServer>,
}

impl Model<'_, '_> {
    /// The pipeline, once loaded.
    fn pipeline(&self) -> Option<&Pipeline> {
        let (target, _) = self.targets.iter().next()?;
        self.pipelines.get(&target.pipeline)
    }

    /// The size of the box the object is worked on in, if it has no mesh.
    fn box_size(&self) -> Option<f32> {
        self.object.as_ref()?.box_size()
    }

    /// Whether what is shown is not yet what the pipeline asks for.
    fn is_settling(&self) -> bool {
        let mut statuses = self.targets.iter().map(|(_, status)| status);
        statuses.any(|status| status.is_none_or(|status| !status.is_settled()))
    }

    /// Whether there is nothing to show yet: no mesh, and no step that runs.
    fn is_empty(&self) -> bool {
        self.box_size().is_some()
            && self
                .pipeline()
                .is_some_and(|pipeline| pipeline.steps.iter().all(|step| !step.enabled))
    }
}

/// Draws the editor over the window, applies what is done in it, and keeps the 3D view
/// beside it.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_panel(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    model: Model,
    history: Res<History>,
    mut slice_kind: ResMut<PickedSliceKind>,
    mut shown: Shown,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<MainCamera>>,
    time: Res<Time<Real>>,
    mut requests: MessageWriter<Action>,
    mut commands: MessageWriter<RunCommand>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let mut actions = Actions::default();
    pipeline_window(&ctx, &mut editor).show(&ctx, |ui| {
        let open = !model.targets.is_empty();
        pipeline::file_buttons(ui, open, &mut requests);
        pipeline::export_buttons(ui, open, &mut slice_kind, &mut requests);
        if !open {
            ui.label("Start a new object, import a mesh or open an object to begin.");
            return;
        }
        if let (Some(size), Some(object)) = (model.box_size(), &model.object) {
            pipeline::work_box(ui, &mut editor, object.model(), size, &mut actions);
        }
        pipeline::steps(ui, &editor, &model, &mut actions);
        history::changes(ui, &history, &mut requests, &mut actions);
    });
    let now = time.elapsed_secs_f64();
    let covered = script_panel(&ctx, editor.placement, |ui| {
        script::contents(ui, &mut editor, &model, now, &mut actions);
    });

    // The toolbar and the key are centred over the 3D view, beside a docked panel.
    let mut view = ctx.viewport_rect();
    match covered {
        Some((Placement::Left, width)) => view.min.x += width,
        Some((_, width)) => view.max.x -= width,
        None => {}
    }
    draw_toolbar(&ctx, view, &mut shown, &mut requests);
    if model.is_empty() {
        draw_empty(&ctx, view);
    }
    draw_legends(&ctx, view, &shown);
    draw_spinner(&ctx, view, model.is_settling());

    apply(&mut editor, actions, &mut commands);
    fit_camera(&mut camera, &window, covered);
    Ok(())
}

/// The pipeline window, on the side away from a docked script panel.
fn pipeline_window(ctx: &egui::Context, editor: &mut Editor) -> egui::Window<'static> {
    let at = if editor.placement == Placement::Right {
        egui::pos2(16.0, 16.0)
    } else {
        egui::pos2(ctx.viewport_rect().right() - PIPELINE_WIDTH - 16.0, 16.0)
    };
    let window = egui::Window::new("Pipeline")
        .default_width(PIPELINE_WIDTH)
        .default_pos(at)
        .resizable(true);
    if std::mem::take(&mut editor.place_pipeline_window) {
        window.current_pos(at)
    } else {
        window
    }
}

/// Draws the script panel with `contents` where `placement` says, and gives the side and
/// the width of the window it covers, if it is docked.
fn script_panel(
    ctx: &egui::Context,
    placement: Placement,
    contents: impl FnOnce(&mut egui::Ui),
) -> Option<(Placement, f32)> {
    let panel = match placement {
        Placement::Left => egui::Panel::left("script_editor_left"),
        Placement::Right => egui::Panel::right("script_editor_right"),
        Placement::Floating => {
            egui::Window::new("Script")
                .default_size([PANEL_WIDTH, 600.0])
                .resizable(true)
                .show(ctx, contents);
            return None;
        }
    };
    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    let shown = panel
        .resizable(true)
        .default_size(PANEL_WIDTH)
        .show(&mut root, contents);
    Some((placement, shown.response.rect.width()))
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
