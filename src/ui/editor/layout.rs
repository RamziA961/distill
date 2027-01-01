//! The editor's layout. There is a bar across the top, the pipeline on the left, and the text
//! of the selected step or module along the bottom. The 3D view takes the rest, with its toolbar and key.
//! This module also applies what the user does in all of these.

use std::collections::BTreeMap;

use bevy::{camera::Viewport, ecs::system::SystemParam, prelude::*, window::PrimaryWindow};
use bevy_egui::{
    EguiContexts,
    egui::{self, LayerId, UiBuilder},
};
use distill_bevy::{
    Coarsened, CurrentWork, GridRoom, Pipeline, PipelineStatus, PipelineStep, ScriptModules,
    ScriptSource, Scripts, SdfData, SdfPipeline, StepError,
};
use distill_core::{ModelUnit, WorkBox};
use distill_gpu::{Modules, Parameter};
use distill_protocol::Command;

use super::{
    Editor, ScriptPlace,
    legends::{draw_empty, draw_legends},
    progress::{self, draw_progress},
    step_name,
    toolbar::{Shown, draw_toolbar},
    view_cube::draw_view_cube,
};
use crate::{
    action::Action,
    command::RunCommand,
    object::{Editing, History, OpenObject, free_module_name},
    ui::{notice, restore_menu::RestoreMenu, theme::padding},
    view::camera::{MainCamera, orbit::OrbitCamera, turn::Turn},
    warnings::ModelWarnings,
};

mod functions;
mod history;
mod modules;
mod pipeline;
mod row;
mod script;
mod script_window;
mod top_bar;
mod values;

pub(super) use functions::Functions;
pub(super) use script_window::ScriptWindowPlugin;
use values::Edited;

/// The initial and the smallest width of the pipeline panel, in logical pixels.
const PIPELINE_WIDTH: f32 = 320.0;
const PIPELINE_LEAST: f32 = 200.0;

/// The space around the content of the pipeline panel, in logical pixels.
const PIPELINE_MARGIN: f32 = padding::PANEL;

/// The initial height of the script panel, in logical pixels.
const SCRIPT_HEIGHT: f32 = 240.0;

/// The smallest part of the window that the panels leave for the 3D view, in logical pixels.
const VIEW_LEAST: f32 = 160.0;

/// What the user did in the editor in this frame. It is applied once everything has been drawn.
#[derive(Default)]
struct Actions {
    select: Option<Selection>,
    /// Changes to the pipeline, sent as commands.
    commands: Vec<Command>,
    /// Whether a value of a step or a module is being dragged.
    dragging: bool,
}

impl Actions {
    /// Takes in what the user did to some values.
    fn edit(&mut self, edited: Edited) {
        self.commands.extend(edited.command);
        self.dragging |= edited.dragging;
    }
}

/// What the user picks in the pipeline panel, to be shown there and in the script panel.
enum Selection {
    /// The step with this number.
    Step(usize),
    /// The module of this name.
    Module(String),
}

/// What is shown below the lists in the pipeline panel, and in the script panel.
enum Selected<'a> {
    /// A step, and its position in the pipeline.
    Step(usize, &'a PipelineStep),
    /// The name and the text of a module.
    Module(&'a str, &'a str),
}

/// The components of the model's entity that the editor reads.
type Target = (
    &'static SdfPipeline,
    Option<&'static PipelineStatus>,
    Option<&'static GridRoom>,
    Option<&'static Coarsened>,
    Option<&'static SdfData>,
    Entity,
);

/// The open object's pipeline, its scripts and its modules.
#[derive(SystemParam)]
pub(super) struct Model<'w, 's> {
    targets: Query<'w, 's, Target>,
    work: CurrentWork<'w, 's>,
    warnings: ModelWarnings<'w, 's>,
    object: Option<Res<'w, OpenObject>>,
    pipelines: Res<'w, Assets<Pipeline>>,
    sources: Res<'w, Assets<ScriptSource>>,
    scripts: Res<'w, Scripts>,
    modules: Res<'w, Assets<ScriptModules>>,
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

    /// How long a model unit is, if the model has a size.
    fn model_unit(&self) -> Option<ModelUnit> {
        self.object.as_ref()?.model_unit()
    }

    /// The longest side of the grid that the model is on.
    fn longest(&self) -> f32 {
        let sdf = self.targets.iter().next().and_then(|target| target.4);
        sdf.map_or(WorkBox::default().side(), |sdf| {
            sdf.grid.extent().max_element()
        })
    }

    /// The module or the step that is selected.
    fn selected(&self, editing: &Editing) -> Option<Selected<'_>> {
        let module = self.modules().and_then(|all| editing.shown_module(all));
        if let Some((name, text)) = module {
            return Some(Selected::Module(name, text));
        }
        let step = self.pipeline()?.steps.get(editing.selected)?;
        Some(Selected::Step(editing.selected, step))
    }

    /// The texts of the object's modules, by name.
    fn modules(&self) -> Option<&BTreeMap<String, String>> {
        let modules = self.modules.get(self.object.as_ref()?.modules())?;
        Some(&modules.0)
    }

    /// A name for a new module. Nothing in the object has it, not even a script that imports from a
    /// module that was removed, because that script would then use the new one.
    pub(super) fn new_module_name(&self, editing: &Editing) -> String {
        let steps = self.pipeline().map_or(&[][..], |pipeline| &pipeline.steps);
        let scripts = steps.iter().filter_map(PipelineStep::script);
        let scripts = scripts.filter_map(|script| self.sources.get(script));
        let modules = || self.modules().into_iter().flatten();
        let texts: Vec<&String> = (scripts.map(|script| &script.text))
            .chain(modules().map(|(_, text)| text))
            .collect();
        free_module_name(|name| {
            modules().any(|(other, _)| other == name)
                || texts.iter().any(|text| text.contains(name))
                || editing.has_shown_module(name)
        })
    }

    /// The object's modules as they were last compiled.
    fn compiled_modules(&self) -> Option<&Modules> {
        self.scripts.modules(self.object.as_ref()?.modules())
    }

    /// Why the step number `step` could not run, if that is the case.
    fn step_error(&self, step: usize) -> Option<&StepError> {
        self.targets.iter().next()?.1?.step_error(step)
    }

    /// The parameters that `script` declares, according to its current text.
    fn parameters(&self, script: &Handle<ScriptSource>) -> Vec<Parameter> {
        let compiled = self.scripts.get(script);
        let compiled = compiled.and_then(|compiled| compiled.script());
        let known = compiled.map_or(&[][..], |script| script.parameters());
        self.sources.get(script).map_or_else(Vec::new, |source| {
            distill_gpu::read_parameters(&source.text, known)
        })
    }

    /// The parameters that the module `name` declares, according to `text`, its current text.
    fn module_parameters(&self, name: &str, text: &str) -> Vec<Parameter> {
        self.object.as_ref().map_or_else(Vec::new, |object| {
            (self.scripts).module_parameters(object.modules(), name, text)
        })
    }

    /// The name of the selected module, if one is.
    fn selected_module(&self, editing: &Editing) -> Option<&str> {
        match self.selected(editing)? {
            Selected::Module(name, _) => Some(name),
            Selected::Step(..) => None,
        }
    }

    /// Whether `step` uses the module `name`, itself or through other modules. This is of the last
    /// version of its script that compiled.
    fn step_uses(&self, step: &PipelineStep, name: &str) -> bool {
        let compiled = step.script().and_then(|script| self.scripts.get(script));
        let script = compiled.and_then(|compiled| compiled.script());
        script.is_some_and(|script| script.modules().contains(name))
    }

    /// Whether the module `user` uses the module `name`.
    fn module_uses(&self, user: &str, name: &str) -> bool {
        let uses = self.compiled_modules().and_then(|all| all.uses(user));
        uses.is_some_and(|uses| uses.contains(name))
    }

    /// Says what is being worked on, or `None` if the model is what the pipeline asks for.
    fn work(&self) -> Option<String> {
        let (.., model) = self.targets.iter().next()?;
        let work = self.work.of(model)?;
        Some(progress::describe(&work, |step| self.step_name(step)))
    }

    /// The name of the step number `step`, as the pipeline panel shows it.
    fn step_name(&self, step: usize) -> Option<String> {
        let step = self.pipeline()?.steps.get(step)?;
        Some(step_name(step, &self.asset_server))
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
    mut editing: ResMut<Editing>,
    model: Model,
    mut history: ResMut<History>,
    mut restore_menu: RestoreMenu,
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
            &mut editing,
            &model,
            &history,
            &mut restore_menu,
            shown.size.text(),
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
                pipeline::add_button(ui, &model, &mut requests);
                modules::list(ui, &editing, &model, &mut actions);
                pipeline::steps(ui, &editing, &model, &mut actions);
                let Some(selected) = model.selected(&editing) else {
                    return;
                };
                ui.separator();
                match selected {
                    Selected::Step(index, step) => {
                        pipeline::step(ui, index, step, &model, &mut actions);
                    }
                    Selected::Module(name, text) => {
                        modules::module(ui, name, text, &model, &mut actions);
                    }
                }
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
            script::contents(ui, &mut editor, &mut editing, &model, now);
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
    if let Some(found) = model.warnings.now() {
        editor.warnings = found;
    }
    draw_legends(&ctx, view, &mut shown, &editor.warnings);
    // The mesh is made from the model, so the model comes first.
    let mesh = || shown.waits_for_mesh().then(|| progress::MAKING_MESH.into());
    draw_progress(&ctx, view, model.work().or_else(mesh));

    if actions.dragging {
        history.hold(now);
    }
    apply(&mut editing, actions, &mut commands);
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
fn apply(editing: &mut Editing, actions: Actions, commands: &mut MessageWriter<RunCommand>) {
    match actions.select {
        Some(Selection::Step(step)) => editing.select_step(step),
        Some(Selection::Module(name)) => editing.select_module(name),
        None => {}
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
