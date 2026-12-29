//! The Export panel, below its button in the top bar. The user picks a format, the system's file
//! dialog asks where to write, and a notice then says what was saved. The window keeps drawing
//! in the meantime, because nothing waits for the GPU, and the files are written on another
//! thread.

use std::{
    ops::ControlFlow,
    path::{Path, PathBuf},
};

use bevy::{
    prelude::*,
    render::renderer::RenderDevice,
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_bevy::{Pipeline, PipelineStatus};
use distill_protocol::{MeshFormat, SliceKind};
use strum::IntoEnumIterator;

use crate::{
    action::Action,
    command::run_sent,
    error::UserError,
    files::{self, Picking, starting_in},
    lengths::Lengths,
    object::{ModelSize, OpenObject, settled},
    output::{
        ExportKind, ExportRequest, Exported, Exporting, OFFERS_SHARP_EDGES, SlicesAs, snapshot,
        start_export, units::MeshUnits,
    },
    ui::{
        dialog,
        notice::{Kind, Notice, Notices},
        theme::{self, Button, Icon, PRIMARY, ROUNDING, Tone, padding, space},
        warning_list,
    },
    warnings::{ModelWarnings, Warning},
};

/// Adds the panel for exporting the model.
pub struct ExportPanelPlugin;

impl Plugin for ExportPanelPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ExportPanel>()
            .add_systems(
                Update,
                (open_panel, finish_dialog, export).chain().after(run_sent),
            )
            .add_systems(EguiPrimaryContextPass, draw_panel)
            .add_systems(Last, finish_writing.run_if(on_message::<AppExit>));
    }
}

/// The format in which to write the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Mesh(MeshFormat),
    Slices,
}

/// The Export panel, and what was last picked in it, which is kept until the app closes.
#[derive(Resource)]
pub struct ExportPanel {
    /// How far an export has got, or `None` while the panel is closed.
    stage: Option<Stage>,
    format: Format,
    /// Whether meshes are made from the scripts themselves instead of the voxels.
    sharp_edges: bool,
    /// What the slices show.
    slices: SliceKind,
    /// The folder of the last export.
    folder: Option<PathBuf>,
    /// Why the last export failed. This is kept until the next one.
    error: Option<UserError>,
}

impl Default for ExportPanel {
    fn default() -> Self {
        Self {
            stage: None,
            format: Format::Mesh(MeshFormat::default()),
            sharp_edges: false,
            slices: SliceKind::default(),
            folder: None,
            error: None,
        }
    }
}

/// From when the model is read on, this has what may be wrong with that model.
enum Stage {
    /// The user is picking a format.
    Choosing,
    /// The user is picking where to write `model`, in the system's dialog.
    Picking {
        dialog: Picking<PathBuf>,
        model: Entity,
    },
    /// Waiting for the steps of `model` to settle before it is written to the path that was
    /// picked.
    Settling { path: PathBuf, model: Entity },
    /// Reading the result back from the GPU.
    Reading(Exporting, Vec<Warning>),
    /// Writing the result on another thread.
    Writing(Task<Result<Exported, UserError>>, Vec<Warning>),
}

impl Stage {
    /// Whether an export is under way: the user has picked everything, and the file is not written
    /// yet.
    fn is_under_way(&self) -> bool {
        match self {
            Self::Choosing | Self::Picking { .. } => false,
            Self::Settling { .. } | Self::Reading(..) | Self::Writing(..) => true,
        }
    }
}

impl ExportPanel {
    /// Whether the system's dialog is open.
    pub fn is_picking(&self) -> bool {
        matches!(self.stage, Some(Stage::Picking { .. }))
    }

    /// Whether an export with sharp edges is under way. It can take long, so the user can cancel it.
    fn is_making_sharp_edges(&self) -> bool {
        self.stage.as_ref().is_some_and(Stage::is_under_way)
            && self.sharp_edges
            && matches!(self.format, Format::Mesh(_))
    }

    /// The request that writes the picked format to `path`.
    fn request(&self, path: &Path) -> Result<ExportRequest, UserError> {
        match self.format {
            Format::Mesh(format) => mesh_request(path, format, self.sharp_edges),
            Format::Slices => slices_request(path, self.slices),
        }
    }
}

/// The request that writes a mesh as `format`, with `sharp_edges` or not, to the picked `path`.
fn mesh_request(
    path: &Path,
    format: MeshFormat,
    sharp_edges: bool,
) -> Result<ExportRequest, UserError> {
    let known: Vec<_> = MeshFormat::iter()
        .map(|format| format.extension())
        .chain(["gltf"])
        .collect();
    let (dir, name) = place_to_write(path, format.extension(), &known)?;
    Ok(ExportRequest {
        dir: Some(dir),
        name: Some(name),
        kind: ExportKind::Mesh {
            format,
            sharp_edges,
        },
    })
}

/// The request that writes slices of `kind` to the single file `path`, which was picked.
fn slices_request(path: &Path, kind: SliceKind) -> Result<ExportRequest, UserError> {
    let extension = snapshot::extension(kind);
    let (dir, name) = place_to_write(path, extension, &["zip", "png"])?;
    Ok(ExportRequest {
        dir: Some(dir),
        name: None,
        kind: ExportKind::Slices(kind, SlicesAs::OneFile(Some(format!("{name}.{extension}")))),
    })
}

/// The folder of the file to write for the picked `path`, and its name without the extension.
/// The user may have left out the extension, or used that of another of the `known` formats.
/// Fails if this gives an existing file that the dialog did not ask about.
fn place_to_write(
    path: &Path,
    extension: &str,
    known: &[&str],
) -> Result<(PathBuf, String), UserError> {
    let unusable = || UserError::new(format!("Cannot write to {}.", path.display()));
    let file = path.file_name().and_then(|name| name.to_str());
    let file = file.ok_or_else(unusable)?;
    let name = match file.rsplit_once('.') {
        Some((name, ending)) if known.iter().any(|known| ending.eq_ignore_ascii_case(known)) => {
            name
        }
        _ => file,
    };
    let written = path.with_file_name(format!("{name}.{extension}"));
    // The dialog asked before replacing the file that was picked, but not this one.
    if written != path && written.exists() {
        return Err(UserError::new(format!(
            "{} is already there. Pick it to replace it, or give another name.",
            written.file_name().unwrap_or_default().display()
        )));
    }
    let dir = path.parent().ok_or_else(unusable)?.to_path_buf();
    Ok((dir, name.to_string()))
}

fn open_panel(mut actions: MessageReader<Action>, mut panel: ResMut<ExportPanel>) {
    for action in actions.read() {
        if !matches!(action, Action::Export | Action::ExportSlices) {
            continue;
        }
        // Do not change this while an export is under way, because the export uses what is
        // picked.
        if !matches!(panel.stage, None | Some(Stage::Choosing)) {
            continue;
        }
        let slices = *action == Action::ExportSlices;
        if panel.stage.is_some() && !slices {
            panel.stage = None;
            continue;
        }
        if panel.stage.is_none() {
            panel.error = None;
            panel.stage = Some(Stage::Choosing);
        }
        if slices {
            panel.format = Format::Slices;
        }
    }
}

/// Asks to which file `object` should be written.
fn open_dialog(panel: &ExportPanel, object: &OpenObject) -> Picking<PathBuf> {
    let beside = object.path().and_then(Path::parent);
    let dialog = starting_in(panel.folder.as_deref().or(beside));
    match panel.format {
        Format::Mesh(format) => {
            let extension = format.extension();
            let name = format!("{}.{extension}", object.export_name());
            files::pick_to_write(dialog.add_filter(format.name(), &[extension]), name)
        }
        Format::Slices => {
            let extension = snapshot::extension(panel.slices);
            let name = snapshot::file_name(object.export_name(), panel.slices);
            files::pick_to_write(dialog.add_filter("PNG slices", &[extension]), name)
        }
    }
}

/// Continues with writing once the dialog has been answered, or goes back to the panel if it was
/// cancelled.
fn finish_dialog(mut panel: ResMut<ExportPanel>) {
    // Avoid marking the panel as changed in every frame.
    if !panel.is_picking() {
        return;
    }
    let Some(Stage::Picking { dialog, model }) = &mut panel.stage else {
        return;
    };
    let Some(answer) = dialog.answer() else {
        return;
    };
    let model = *model;
    let Some(path) = answer else {
        panel.stage = Some(Stage::Choosing);
        return;
    };
    panel.folder = path.parent().map(Path::to_path_buf);
    panel.stage = Some(Stage::Settling { path, model });
}

/// Continues an export that is under way as far as possible in this frame, and reports the
/// result once it is done.
fn export(world: &mut World) {
    let stage = &world.resource::<ExportPanel>().stage;
    if !stage.as_ref().is_some_and(Stage::is_under_way) {
        return;
    }
    let mut panel = world.resource_mut::<ExportPanel>();
    let stage = panel.stage.take().expect("checked above");
    let result = advance(world, stage);
    let mut panel = world.resource_mut::<ExportPanel>();
    match result {
        Ok(ControlFlow::Continue(stage)) => panel.stage = Some(stage),
        Ok(ControlFlow::Break((outcome, warnings))) => {
            let mut notices = world.resource_mut::<Notices>();
            if let Some(notice) = saved(&outcome) {
                notices.show(notice);
            }
            notices.dismiss(WARNINGS);
            if !warnings.is_empty() {
                notices.show(saved_with(&warnings));
            }
        }
        Err(error) => {
            panel.error = Some(error);
            panel.stage = Some(Stage::Choosing);
        }
    }
}

/// Lets files that are being written finish before the app closes.
fn finish_writing(mut panel: ResMut<ExportPanel>) {
    if let Some(Stage::Writing(task, _)) = panel.stage.take()
        && let Err(error) = block_on(task)
    {
        error!("{error}");
    }
}

/// What an export wrote, and what may be wrong with the model that it wrote.
type Done = (Exported, Vec<Warning>);

/// The next stage for an export that is at `stage`, or what it wrote if it is done.
fn advance(world: &mut World, stage: Stage) -> Result<ControlFlow<Done, Stage>, UserError> {
    let stage = match stage {
        Stage::Settling { path, model } => {
            let is_open = |object: &OpenObject| object.model() == model;
            if !world.get_resource::<OpenObject>().is_some_and(is_open) {
                // An agent did this, or the user did it in the window while the steps settled.
                return Err(UserError::new(
                    "Nothing was exported: the object was replaced first.",
                ));
            }
            let request = world.resource::<ExportPanel>().request(&path)?;
            if settled(world) {
                let warnings = world.run_system_cached(|warnings: ModelWarnings| warnings.now());
                let warnings = warnings.ok().flatten().unwrap_or_default();
                Stage::Reading(start_export(world, request)?, warnings)
            } else {
                Stage::Settling { path, model }
            }
        }
        Stage::Reading(exporting, warnings) => {
            if exporting.is_ready(world.resource::<RenderDevice>())? {
                let task = AsyncComputeTaskPool::get().spawn(exporting.write());
                Stage::Writing(task, warnings)
            } else {
                Stage::Reading(exporting, warnings)
            }
        }
        Stage::Writing(mut task, warnings) => match block_on(poll_once(&mut task)) {
            Some(written) => return Ok(ControlFlow::Break((written?, warnings))),
            None => Stage::Writing(task, warnings),
        },
        stage => stage,
    };
    Ok(ControlFlow::Continue(stage))
}

/// A notice that says what was written, according to `exported`.
fn saved(exported: &Exported) -> Option<Notice> {
    let Exported::Files { dir, files, .. } = exported else {
        return None;
    };
    let names = files.iter().filter_map(|file| file.file_name()?.to_str());
    Some(Notice {
        about: "export",
        kind: Kind::Done,
        text: format!("Saved {}", names.collect::<Vec<_>>().join(", ")),
        more: files::place(dir),
        seconds: SAVED_SECONDS,
    })
}

/// A notice of the `warnings` about the model that was saved.
fn saved_with(warnings: &[Warning]) -> Notice {
    let texts: Vec<_> = warnings.iter().map(Warning::text).collect();
    let text = texts.join(". ");
    Notice {
        about: WARNINGS,
        kind: Kind::Warning,
        more: format!("This may be wrong with the model that was saved: {text}."),
        text,
        seconds: WARNED_SECONDS,
    }
}

/// The subject of the notice of what may be wrong with the model that was saved.
const WARNINGS: &str = "export warnings";
/// The width of the panel without its margins, in logical pixels.
const WIDTH: f32 = 336.0;
/// How long to show the notice about what was saved, in seconds.
const SAVED_SECONDS: f32 = 5.0;
/// How long to show the notice about what may be wrong with it, in seconds.
const WARNED_SECONDS: f32 = 10.0;

fn button_id() -> egui::Id {
    egui::Id::new("export button")
}

/// Makes the panel open below `button`.
pub fn place_panel(ctx: &egui::Context, button: egui::Rect) {
    ctx.data_mut(|data| data.insert_temp(button_id(), button));
}

/// An area on top of the rest of the window, below the Export button.
fn area(ctx: &egui::Context, name: &str) -> (egui::Area, egui::Rect) {
    let button = ctx.data(|data| data.get_temp(button_id()));
    let button = button.unwrap_or(egui::Rect::ZERO);
    let area = egui::Area::new(egui::Id::new(name))
        .order(egui::Order::Foreground)
        .fixed_pos(button.left_bottom() + egui::vec2(0.0, 6.0));
    (area, button)
}

fn frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::window(ui.style()).inner_margin(padding::PANEL)
}

#[allow(clippy::too_many_arguments)]
fn draw_panel(
    mut contexts: EguiContexts,
    mut panel: ResMut<ExportPanel>,
    object: Option<Res<OpenObject>>,
    warnings: ModelWarnings,
    pipelines: Res<Assets<Pipeline>>,
    mut model_size: ModelSize,
    mut requests: MessageWriter<Action>,
    statuses: Query<&PipelineStatus>,
    mut was_open: Local<bool>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let opened = !std::mem::replace(&mut *was_open, panel.stage.is_some());
    if panel.stage.is_none() {
        return Ok(());
    }
    if opened {
        // The keys now go to this panel, and not to the script.
        ctx.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
    }
    // If a key is pressed on a button, it is for that button. If a dialog is open on top of the
    // panel, keys are for the dialog.
    let under = dialog::is_open(&ctx);
    let enter = !under
        && ctx.memory(|memory| memory.focused().is_none())
        && ctx.input(|input| input.key_pressed(egui::Key::Enter));
    let escape = !under && ctx.input(|input| input.key_pressed(egui::Key::Escape));
    let panel = &mut *panel;
    let doing = match &panel.stage {
        Some(Stage::Picking { .. }) => Some("Choose where to save…"),
        Some(Stage::Settling { .. }) if !statuses.iter().all(PipelineStatus::is_settled) => {
            Some("Waiting for the steps…")
        }
        Some(stage) if stage.is_under_way() => Some("Saving…"),
        _ => None,
    };
    let ready = doing.is_none() && object.is_some();
    // Only meshes have a size, so nothing is measured for slices.
    let is_mesh = matches!(panel.format, Format::Mesh(_));
    let sides = object.as_ref().filter(|_| is_mesh).and_then(|object| {
        let pipeline = object.pipeline(&pipelines)?;
        model_size.sides(object, &pipeline.steps).ok()
    });
    let (area, button) = area(&ctx, "export");
    let shown = area.show(&ctx, |ui| {
        frame(ui)
            .show(ui, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing.y = space::LARGE;
                ui.add_enabled_ui(doing.is_none(), |ui| {
                    format_cards(ui, &mut panel.format);
                    match panel.format {
                        Format::Slices => slice_kinds(ui, &mut panel.slices),
                        Format::Mesh(_) if OFFERS_SHARP_EDGES => {
                            mesh_edges(ui, &mut panel.sharp_edges)
                        }
                        Format::Mesh(_) => {}
                    }
                    let about = about(panel.format, panel.slices);
                    theme::quiet(ui, about);
                    if let Some(sides) = sides {
                        let lengths =
                            Lengths::new(object.as_ref().and_then(|object| object.model_unit()));
                        if size(ui, sides, lengths) {
                            requests.write(Action::Size);
                        }
                    }
                    if let (Format::Mesh(format), Some(object)) = (panel.format, &object) {
                        let about = MeshUnits::new(format, object.model_unit()).about();
                        match about.is_warning {
                            true => theme::message(ui, Tone::Warning, &about.text),
                            false => theme::quiet(ui, &about.text),
                        }
                    }
                });
                // They do not stop an export, as the model may be meant to be so.
                if let Some(warnings) = warnings.now() {
                    warning_list::boxed(ui, &warnings);
                }
                if let Some(error) = &panel.error {
                    theme::message(ui, Tone::Error, &error.to_string());
                }
                let text = match (doing, &object, panel.format) {
                    (Some(doing), ..) => doing,
                    (None, None, _) => "No object is open",
                    (None, _, Format::Mesh(MeshFormat::Stl)) => "Export STL…",
                    (None, _, Format::Mesh(MeshFormat::Obj)) => "Export OBJ…",
                    (None, _, Format::Mesh(MeshFormat::Gltf)) => "Export glTF…",
                    (None, _, Format::Slices) => "Export slices…",
                };
                if panel.is_making_sharp_edges() {
                    if ui.add(Button::secondary("Cancel").full_width()).clicked() {
                        // This drops the work, which stops it.
                        panel.stage = Some(Stage::Choosing);
                    }
                    false
                } else {
                    ui.add_enabled(ready, Button::primary(text).full_width())
                        .clicked()
                }
            })
            .inner
    });
    let export = shown.inner || (ready && enter);
    // While a list is open, a click or Escape only closes the list. Whether one is open is only
    // known once it has been drawn.
    let list_open = ctx.any_popup_open();
    // The button in the top bar already closes the panel itself.
    let on_button = (ctx.pointer_interact_pos()).is_some_and(|pointer| button.contains(pointer));
    let outside = shown.response.clicked_elsewhere() && !on_button;
    if let (true, Some(object)) = (export, object) {
        panel.error = None;
        panel.stage = Some(Stage::Picking {
            dialog: open_dialog(panel, &object),
            model: object.model(),
        });
    } else if (outside || escape) && !list_open && doing.is_none() {
        panel.stage = None;
    }
    Ok(())
}

/// Shows how large a mesh whose `sides` are in model units will be, and a link to change that.
/// Returns whether the link was clicked.
fn size(ui: &mut egui::Ui, sides: Vec3, lengths: Lengths) -> bool {
    let sides = lengths.sides(&sides.to_array());
    let (text, change) = match lengths.has_unit() {
        true => (sides, "Change"),
        false => (format!("{sides} model units"), "Set size"),
    };
    ui.horizontal(|ui| {
        ui.label(text)
            .on_hover_text("The size of the exported mesh along X, Y and Z");
        ui.link(change).clicked()
    })
    .inner
}

/// What a file of `format` is for or, for images, what the `slices` show.
fn about(format: Format, slices: SliceKind) -> &'static str {
    match format {
        Format::Mesh(MeshFormat::Stl) => "A mesh for slicers and 3D printing.",
        Format::Mesh(MeshFormat::Obj) => "A mesh for other 3D software.",
        Format::Mesh(MeshFormat::Gltf) => "A mesh for games, the web and Blender.",
        Format::Slices => match slices {
            SliceKind::Occupancy => "An image a layer: white outside, black inside.",
            SliceKind::SignedDistance => {
                "An image a layer: blue inside, red outside, green near the surface."
            }
            SliceKind::AbsoluteDistance => {
                "An image a layer: black near the surface to white far from it."
            }
            SliceKind::MaximumSurfaceProjection => {
                "One image from above, brightest where the surface is."
            }
        },
    }
}

/// The formats next to each other, each as an icon above its name.
fn format_cards(ui: &mut egui::Ui, picked: &mut Format) {
    const CARDS: [(Format, Icon, &str); 4] = [
        (Format::Mesh(MeshFormat::Stl), Icon::StlMesh, "STL"),
        (Format::Mesh(MeshFormat::Obj), Icon::ObjMesh, "OBJ"),
        (Format::Mesh(MeshFormat::Gltf), Icon::GltfMesh, "glTF"),
        (Format::Slices, Icon::Slices, "PNG slices"),
    ];
    const BETWEEN: f32 = space::MEDIUM;
    let width = (WIDTH - (CARDS.len() - 1) as f32 * BETWEEN) / CARDS.len() as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = BETWEEN;
        for (format, icon, name) in CARDS {
            let (rect, card) =
                ui.allocate_exact_size(egui::vec2(width, 64.0), egui::Sense::click());
            card.widget_info(|| {
                let on = *picked == format;
                egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name)
            });
            if card.clicked() {
                *picked = format;
            }
            let look = ui.style().interact(&card);
            // Only draw an outline, because the filled button is the one below.
            let (fill, stroke, color) = if *picked == format {
                let outline = egui::Stroke::new(1.5, PRIMARY.on_fill);
                (PRIMARY.fill.gamma_multiply(0.45), outline, PRIMARY.on_fill)
            } else {
                (look.weak_bg_fill, look.bg_stroke, look.text_color())
            };
            let painter = ui.painter();
            painter.rect(rect, ROUNDING, fill, stroke, egui::StrokeKind::Inside);
            let name_size = egui::TextStyle::Body.resolve(ui.style()).size;
            for (up, size, text) in [
                (9.0, theme::LARGE_ICON_SIZE, icon.glyph()),
                (-18.0, name_size, name),
            ] {
                painter.text(
                    rect.center() - egui::vec2(0.0, up),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(size),
                    color,
                );
            }
        }
    });
}

/// A list to pick how the edges of a mesh come out, and what the picked choice means.
fn mesh_edges(ui: &mut egui::Ui, sharp: &mut bool) {
    let name = |sharp| match sharp {
        true => "Sharp edges",
        false => "Standard",
    };
    list(ui, "mesh edges", name(*sharp), |ui| {
        for one in [false, true] {
            ui.selectable_value(sharp, one, name(one));
        }
    });
    let about = match sharp {
        true => "Keeps edges sharp. It takes longer, and not every step allows it.",
        false => "Works for every model. Edges come out very slightly rounded.",
    };
    theme::quiet(ui, about);
}

/// A list to pick what the slices show.
fn slice_kinds(ui: &mut egui::Ui, picked: &mut SliceKind) {
    list(ui, "slice kind", picked.name(), |ui| {
        for kind in SliceKind::iter() {
            ui.selectable_value(picked, kind, kind.name());
        }
    });
}

/// A list as wide as the panel, which shows what is `picked` and opens to show `choices`.
fn list(ui: &mut egui::Ui, id: &str, picked: &str, choices: impl FnOnce(&mut egui::Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = theme::ROW_HEIGHT;
        egui::ComboBox::from_id_salt(id)
            .width(WIDTH)
            .selected_text(picked)
            .show_ui(ui, choices);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("distill-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_mesh_is_written_as_the_format_picked_whatever_its_name_ends_in() {
        let dir = folder("export-names");
        for (picked, name) in [
            ("cow.stl", "cow"),
            ("cow", "cow"),
            ("cow.OBJ", "cow"),
            ("cow.v2", "cow.v2"),
        ] {
            let request = mesh_request(&dir.join(picked), MeshFormat::Stl, false);
            let expected = ExportRequest {
                dir: Some(dir.clone()),
                name: Some(name.into()),
                kind: ExportKind::Mesh {
                    format: MeshFormat::Stl,
                    sharp_edges: false,
                },
            };
            assert_eq!(request, Ok(expected), "{picked}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The system's dialog asks before replacing the file that was picked, but not before
    /// replacing any other.
    #[test]
    fn a_file_the_dialog_did_not_name_is_not_replaced() {
        let dir = folder("export-replaces");
        std::fs::write(dir.join("cow.stl"), "").unwrap();
        assert!(mesh_request(&dir.join("cow.stl"), MeshFormat::Stl, false).is_ok());
        assert!(mesh_request(&dir.join("cow"), MeshFormat::Stl, false).is_err());
        assert!(mesh_request(&dir.join("cow"), MeshFormat::Obj, false).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn slices_are_written_as_one_file() {
        let dir = folder("export-slices");
        let written = |picked: &str, kind| slices_request(&dir.join(picked), kind).unwrap().kind;
        let file =
            |kind, name: &str| ExportKind::Slices(kind, SlicesAs::OneFile(Some(name.into())));
        let (many, one) = (SliceKind::Occupancy, SliceKind::MaximumSurfaceProjection);
        assert_eq!(written("cow.zip", many), file(many, "cow.zip"));
        assert_eq!(written("cow", many), file(many, "cow.zip"));
        assert_eq!(written("cow.zip", one), file(one, "cow.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
