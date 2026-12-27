//! The editor's layout. There is a bar across the top, the pipeline on the left, and the script
//! of the selected step along the bottom. The 3D view takes the rest, with its toolbar and key.
//! This module also applies what the user does in all of these.

use bevy::{camera::Viewport, ecs::system::SystemParam, prelude::*, window::PrimaryWindow};
use bevy_egui::{
    EguiContexts,
    egui::{self, LayerId, UiBuilder},
};
use distill_bevy::{
    Coarsened, GridRoom, Pipeline, PipelineStatus, PipelineStep, ScriptSource, Scripts, SdfData,
    SdfPipeline, StepError, VoxelResolution,
};
use distill_core::WorkBox;
use distill_gpu::Parameter;

use super::{
    Editor, ScriptPlace,
    legends::{draw_empty, draw_legends, draw_spinner},
    toolbar::{Shown, draw_toolbar},
    view_cube::draw_view_cube,
    warnings::Warning,
};
use crate::{
    camera::{MainCamera, orbit::OrbitCamera, turn::Turn},
    command::{Command, RunCommand},
    keymap::Action,
    notice,
    object::{History, OpenObject},
    recovery::Recovery,
};

mod functions;
mod history;
mod pipeline;
mod script;
mod script_window;
mod top_bar;
mod values;

pub(super) use functions::Functions;
pub(super) use script_window::ScriptWindowPlugin;

/// The initial and the smallest width of the pipeline panel, in logical pixels.
const PIPELINE_WIDTH: f32 = 320.0;
const PIPELINE_LEAST: f32 = 200.0;

/// The space around the content of the pipeline panel, in logical pixels.
const PIPELINE_MARGIN: i8 = 10;

/// The initial height of the script panel, in logical pixels.
const SCRIPT_HEIGHT: f32 = 240.0;

/// The smallest part of the window that the panels leave for the 3D view, in logical pixels.
const VIEW_LEAST: f32 = 160.0;

/// What the user did in the editor in this frame. It is applied once everything has been drawn.
#[derive(Default)]
struct Actions {
    select: Option<usize>,
    /// Changes to the pipeline, sent as commands.
    commands: Vec<Command>,
    /// Whether one of a step's values is being dragged.
    dragging: bool,
}

/// The components of the model's entity that the editor reads.
type Target = (
    &'static SdfPipeline,
    Option<&'static PipelineStatus>,
    Option<&'static GridRoom>,
    Option<&'static Coarsened>,
    Option<&'static SdfData>,
);

/// The open object's pipeline and its scripts.
#[derive(SystemParam)]
pub(super) struct Model<'w, 's> {
    targets: Query<'w, 's, Target>,
    resolution: Res<'w, VoxelResolution>,
    object: Option<Res<'w, OpenObject>>,
    pipelines: Res<'w, Assets<Pipeline>>,
    sources: Res<'w, Assets<ScriptSource>>,
    scripts: Res<'w, Scripts>,
    asset_server: Res<'w, AssetServer>,
}

impl Model<'_, '_> {
    /// The pipeline, once it has loaded.
    pub(super) fn pipeline(&self) -> Option<&Pipeline> {
        let (target, ..) = self.targets.iter().next()?;
        self.pipelines.get(&target.pipeline)
    }

    /// The size of the box in which the object is worked on, if it has no mesh.
    fn box_size(&self) -> Option<f32> {
        self.object.as_ref()?.box_size()
    }

    /// The longest side of the grid that the model is on.
    fn longest(&self) -> f32 {
        let sdf = self.targets.iter().next().and_then(|target| target.4);
        sdf.map_or(WorkBox::default().side(), |sdf| {
            sdf.grid.extent().max_element()
        })
    }

    /// The selected step, and its position in the pipeline.
    fn selected(&self, editor: &Editor) -> Option<(usize, &PipelineStep)> {
        let step = self.pipeline()?.steps.get(editor.selected)?;
        Some((editor.selected, step))
    }

    /// Why the step number `step` could not run, if that is the case.
    fn step_error(&self, step: usize) -> Option<&StepError> {
        self.targets.iter().next()?.1?.step_error(step)
    }

    /// The parameters that `script` declares, according to its current text.
    fn parameters(&self, script: &Handle<ScriptSource>) -> Vec<Parameter> {
        let compiled = self.scripts.get(script);
        let compiled = compiled.and_then(|compiled| compiled.script());
        self.sources.get(script).map_or_else(Vec::new, |source| {
            distill_gpu::read_parameters(&source.text, compiled)
        })
    }

    /// What may be wrong with the model that is shown. This is `None` while the model settles,
    /// because it is not known yet.
    fn warnings(&self) -> Option<Vec<Warning>> {
        let Some((_, status, room, coarsened, _)) = self.targets.iter().next() else {
            return Some(Vec::new());
        };
        let status = status.filter(|status| status.is_settled())?;
        let steps = self.pipeline()?.steps.len();
        Some(Warning::of(
            room,
            coarsened,
            *self.resolution,
            status,
            steps,
        ))
    }

    /// Whether what is shown is not yet what the pipeline asks for.
    fn is_settling(&self) -> bool {
        let mut statuses = self.targets.iter().map(|(_, status, ..)| status);
        statuses.any(|status| status.is_none_or(|status| !status.is_settled()))
    }

    /// Whether there is nothing to show yet, because there is no mesh and no step that runs.
    pub(super) fn is_empty(&self) -> bool {
        self.box_size().is_some()
            && self
                .pipeline()
                .is_some_and(|pipeline| pipeline.steps.iter().all(|step| !step.enabled))
    }
}

/// Draws the editor over the window, applies what the user does in it, and keeps the 3D view
/// next to it.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_editor(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    model: Model,
    mut history: ResMut<History>,
    mut recovery: Option<ResMut<Recovery>>,
    mut shown: Shown,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&mut Camera, &OrbitCamera), With<MainCamera>>,
    time: Res<Time<Real>>,
    mut requests: MessageWriter<Action>,
    mut turns: MessageWriter<Turn>,
    mut commands: MessageWriter<RunCommand>,
) -> Result {
    let (mut camera, orbit) = camera.into_inner();
    let ctx = contexts.ctx_mut()?.clone();
    let mut actions = Actions::default();
    let now = time.elapsed_secs_f64();
    let mut root = root_ui(&ctx);
    egui::Panel::top("top bar").show(&mut root, |ui| {
        top_bar::contents(
            ui,
            &mut editor,
            &model,
            &history,
            recovery.as_deref_mut(),
            &mut requests,
            &mut actions,
        );
    });
    // If a panel is dragged below its smallest size, it is hidden. It can be shown again with
    // its edge, or with the button in the top bar.
    let mut show_pipeline = editor.show_pipeline;
    let docked = editor.script == ScriptPlace::Panel;
    let mut show_script = docked;
    egui::Panel::left("pipeline")
        .resizable(true)
        .default_size(PIPELINE_WIDTH)
        .min_size(PIPELINE_LEAST)
        .max_size((root.available_width() - VIEW_LEAST).max(0.0))
        .frame(egui::Frame::side_top_panel(root.style()).inner_margin(PIPELINE_MARGIN))
        .show_collapsible(&mut root, &mut show_pipeline, |ui| {
            // Keep the panel as wide as the user left it, however little there is in it.
            let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
            scroll.show(ui, |ui| {
                pipeline::steps(ui, &editor, &model, &mut requests, &mut actions);
                pipeline::selected_step(ui, &editor, &model, &mut actions);
            });
        });
    egui::Panel::bottom("script")
        .resizable(true)
        .default_size(SCRIPT_HEIGHT)
        .max_size((root.available_height() - VIEW_LEAST).max(0.0))
        .show_collapsible(&mut root, &mut show_script, |ui| {
            // Keep the panel as tall as the user left it, however little there is to show for
            // the step.
            ui.expand_to_include_rect(ui.max_rect());
            script::contents(ui, &mut editor, &model, now);
        });
    editor.show_pipeline = show_pipeline;
    if show_script != docked {
        editor.script = match show_script {
            true => ScriptPlace::Panel,
            false => ScriptPlace::Hidden,
        };
    }
    let view = root.available_rect_before_wrap();

    let toolbar = draw_toolbar(&ctx, view, &mut shown, &mut requests);
    let rotation = orbit.rotation();
    draw_view_cube(&ctx, view, toolbar, rotation, &mut turns, &mut requests);
    notice::place(&ctx, view, toolbar);
    if model.is_empty() {
        draw_empty(&ctx, view);
    }
    // While the model settles, keep the last warnings, so that they do not flicker.
    if let Some(found) = model.warnings() {
        editor.warnings = found;
    }
    draw_legends(&ctx, view, &shown, &editor.warnings);
    draw_spinner(&ctx, view, model.is_settling());

    if actions.dragging {
        history.hold(now);
    }
    apply(&mut editor, actions, &mut commands);
    fit_camera(&mut camera, &window, view);
    Ok(())
}

/// All of the window in which `ctx` draws, for the panels to divide between them.
fn root_ui(ctx: &egui::Context) -> egui::Ui {
    egui::Ui::new(
        ctx.clone(),
        "root".into(),
        UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.viewport_rect()),
    )
}

/// Applies what the user did to the editor, and sends the changes to the pipeline.
fn apply(editor: &mut Editor, actions: Actions, commands: &mut MessageWriter<RunCommand>) {
    if let Some(step) = actions.select {
        editor.selected = step;
    }
    commands.write_batch(actions.commands.into_iter().map(RunCommand));
}

/// Keeps the 3D camera drawing in `view`, the part of the window that the panels leave.
fn fit_camera(camera: &mut Camera, window: &Window, view: egui::Rect) {
    let size = window.physical_size();
    let physical = |pos: egui::Pos2| {
        let pos = Vec2::new(pos.x, pos.y) * window.scale_factor();
        pos.round().max(Vec2::ZERO).as_uvec2()
    };
    // This must be at least one pixel within the window, as a camera cannot draw into less.
    let min = physical(view.min).min(size.saturating_sub(UVec2::ONE));
    let max = physical(view.max).min(size).max(min + 1);
    let viewport = Some(Viewport {
        physical_position: min,
        physical_size: max - min,
        ..default()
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
    use bevy::window::WindowResolution;

    use super::*;

    /// The camera draws in the area that the panels leave, at the window's scale. This is always
    /// at least one pixel of the window, however little the panels leave.
    #[test]
    fn the_camera_draws_in_what_the_panels_leave() {
        let window = Window {
            resolution: WindowResolution::new(1000, 800).with_scale_factor_override(2.0),
            ..default()
        };
        let fitted = |min: [f32; 2], max: [f32; 2]| {
            let mut camera = Camera::default();
            let view = egui::Rect::from_min_max(min.into(), max.into());
            fit_camera(&mut camera, &window, view);
            let viewport = camera.viewport.unwrap();
            (viewport.physical_position, viewport.physical_size)
        };
        assert_eq!(
            fitted([100.0, 20.0], [500.0, 300.0]),
            (UVec2::new(200, 40), UVec2::new(800, 560))
        );
        assert_eq!(
            fitted([500.0, 400.0], [500.0, 400.0]),
            (UVec2::new(999, 799), UVec2::ONE)
        );
        assert_eq!(fitted([100.0, 20.0], [90.0, 10.0]).1, UVec2::ONE);
    }
}
