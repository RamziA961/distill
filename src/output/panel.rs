//! The Export panel, under its button in the top bar: picks a format, asks the system's file
//! dialog where to write, and notes what was saved. The window keeps drawing meanwhile: the
//! GPU is not waited for, and the files are written on another thread.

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
use distill_bevy::PipelineStatus;
use distill_protocol::{MeshFormat, SliceKind};
use strum::IntoEnumIterator;

use super::{ExportKind, ExportRequest, Exporting, SlicesAs, snapshot, start_export};
use crate::{
    command::{CommandError, Outcome, run_sent},
    dialog::{self, FAILED, MARGIN, QUIET, ROUNDING},
    editor::Icon,
    files::{self, Picking, starting_in},
    keymap::Action,
    object::OpenObject,
};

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

/// What to write the result as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Mesh(MeshFormat),
    Slices,
}

/// The Export panel, and what was last picked in it, kept until the app closes.
#[derive(Resource)]
pub struct ExportPanel {
    /// How far an export has got, or `None` while the panel is closed.
    stage: Option<Stage>,
    format: Format,
    /// What slices show.
    slices: SliceKind,
    /// The folder last exported to.
    folder: Option<PathBuf>,
    /// Why the last export failed, until the next.
    error: Option<CommandError>,
    /// What the last export wrote, shown for a while.
    saved: Option<Saved>,
}

impl Default for ExportPanel {
    fn default() -> Self {
        Self {
            stage: None,
            format: Format::Mesh(MeshFormat::default()),
            slices: SliceKind::default(),
            folder: None,
            error: None,
            saved: None,
        }
    }
}

/// What an export wrote.
struct Saved {
    what: String,
    /// The folder it is in.
    folder: PathBuf,
    /// How much longer to show it, in seconds.
    left: f32,
}

enum Stage {
    /// Picking a format.
    Choosing,
    /// Picking where to write `model`, in the system's dialog.
    Picking {
        dialog: Picking<PathBuf>,
        model: Entity,
    },
    /// Waiting for `model`'s steps to settle, to write it to the path picked.
    Settling { path: PathBuf, model: Entity },
    /// Reading the result back from the GPU.
    Reading(Exporting),
    /// Writing it, on another thread.
    Writing(Task<Result<Outcome, CommandError>>),
}

impl ExportPanel {
    /// Whether the system's dialog is open.
    pub fn is_picking(&self) -> bool {
        matches!(self.stage, Some(Stage::Picking { .. }))
    }

    /// What writes the format picked to `path`.
    fn request(&self, path: &Path) -> Result<ExportRequest, CommandError> {
        match self.format {
            Format::Mesh(format) => mesh_request(path, format),
            Format::Slices => slices_request(path, self.slices),
        }
    }
}

/// What writes a mesh as `format` to `path`, as picked.
fn mesh_request(path: &Path, format: MeshFormat) -> Result<ExportRequest, CommandError> {
    let known: Vec<_> = MeshFormat::iter()
        .map(|format| format.extension())
        .collect();
    let (dir, name) = place_to_write(path, format.extension(), &known)?;
    Ok(ExportRequest {
        dir: Some(dir),
        name: Some(name),
        kind: ExportKind::Mesh(format),
    })
}

/// What writes slices of `kind` to the one file `path`, as picked.
fn slices_request(path: &Path, kind: SliceKind) -> Result<ExportRequest, CommandError> {
    let extension = snapshot::extension(kind);
    let (dir, name) = place_to_write(path, extension, &["zip", "png"])?;
    Ok(ExportRequest {
        dir: Some(dir),
        name: None,
        kind: ExportKind::Slices(kind, SlicesAs::OneFile(Some(format!("{name}.{extension}")))),
    })
}

/// The folder, and the name without its extension, of the file to write for `path`, as
/// picked: its extension may have been left out, or be another of those `known`. Refused if
/// that is a file the dialog did not ask about.
fn place_to_write(
    path: &Path,
    extension: &str,
    known: &[&str],
) -> Result<(PathBuf, String), CommandError> {
    let unusable = || CommandError::new(format!("Cannot write to {}.", path.display()));
    let file = path.file_name().and_then(|name| name.to_str());
    let file = file.ok_or_else(unusable)?;
    let name = match file.rsplit_once('.') {
        Some((name, ending)) if known.iter().any(|known| ending.eq_ignore_ascii_case(known)) => {
            name
        }
        _ => file,
    };
    let written = path.with_file_name(format!("{name}.{extension}"));
    // The dialog asked before replacing the file picked, not this one.
    if written != path && written.exists() {
        return Err(CommandError::new(format!(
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
        // Not while an export is under way, which goes by what is picked.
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
            panel.saved = None;
            panel.stage = Some(Stage::Choosing);
        }
        if slices {
            panel.format = Format::Slices;
        }
    }
}

/// Asks which file to write `object` to.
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

/// Goes on to write once the dialog is answered, or back to the panel if it was cancelled.
fn finish_dialog(mut panel: ResMut<ExportPanel>) {
    // Not marked as changed each frame.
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

/// Takes an export under way as far as it can go this frame, and notes how it went once it
/// is done.
fn export(world: &mut World) {
    let stage = &world.resource::<ExportPanel>().stage;
    if matches!(stage, None | Some(Stage::Choosing | Stage::Picking { .. })) {
        return;
    }
    let mut panel = world.resource_mut::<ExportPanel>();
    let stage = panel.stage.take().expect("checked above");
    let result = advance(world, stage);
    let mut panel = world.resource_mut::<ExportPanel>();
    match result {
        Ok(ControlFlow::Continue(stage)) => panel.stage = Some(stage),
        Ok(ControlFlow::Break(outcome)) => panel.saved = saved(outcome),
        Err(error) => {
            panel.error = Some(error);
            panel.stage = Some(Stage::Choosing);
        }
    }
}

/// Lets files being written be finished before the app closes.
fn finish_writing(mut panel: ResMut<ExportPanel>) {
    if let Some(Stage::Writing(task)) = panel.stage.take()
        && let Err(error) = block_on(task)
    {
        error!("{error}");
    }
}

/// The stage an export at `stage` goes on with, or what it wrote once it is done.
fn advance(world: &mut World, stage: Stage) -> Result<ControlFlow<Outcome, Stage>, CommandError> {
    let stage = match stage {
        Stage::Settling { path, model } => {
            let is_open = |object: &OpenObject| object.model() == model;
            if !world.get_resource::<OpenObject>().is_some_and(is_open) {
                // By an agent, or in the window while the steps settled.
                return Err(CommandError::new(
                    "Nothing was exported: the object was replaced first.",
                ));
            }
            let request = world.resource::<ExportPanel>().request(&path)?;
            if crate::job::settled(world) {
                Stage::Reading(start_export(world, request)?)
            } else {
                Stage::Settling { path, model }
            }
        }
        Stage::Reading(exporting) => {
            if exporting.is_ready(world.resource::<RenderDevice>())? {
                Stage::Writing(AsyncComputeTaskPool::get().spawn(exporting.write()))
            } else {
                Stage::Reading(exporting)
            }
        }
        Stage::Writing(mut task) => match block_on(poll_once(&mut task)) {
            Some(written) => return written.map(ControlFlow::Break),
            None => Stage::Writing(task),
        },
        stage => stage,
    };
    Ok(ControlFlow::Continue(stage))
}

/// What `outcome` says was written.
fn saved(outcome: Outcome) -> Option<Saved> {
    let Outcome::Written { dir, files } = outcome else {
        return None;
    };
    let names = files.iter().filter_map(|file| file.file_name()?.to_str());
    Some(Saved {
        what: names.collect::<Vec<_>>().join(", "),
        folder: dir,
        left: SAVED_SECONDS,
    })
}

/// The panel's width, in logical pixels, within its margins.
const WIDTH: f32 = 272.0;
/// The space between its parts.
const GAP: f32 = 12.0;
/// How long what was saved is shown, in seconds.
const SAVED_SECONDS: f32 = 5.0;
/// The most of that one frame uses up, in seconds: writing holds frames up in a browser.
const LONGEST_FRAME: f32 = 0.1;

fn button_id() -> egui::Id {
    egui::Id::new("export button")
}

/// Has the panel open under `button`.
pub fn place_panel(ctx: &egui::Context, button: egui::Rect) {
    ctx.data_mut(|data| data.insert_temp(button_id(), button));
}

/// An area over the rest of the window, under the Export button.
fn area(ctx: &egui::Context, name: &str) -> (egui::Area, egui::Rect) {
    let button = ctx.data(|data| data.get_temp(button_id()));
    let button = button.unwrap_or(egui::Rect::ZERO);
    let area = egui::Area::new(egui::Id::new(name))
        .order(egui::Order::Foreground)
        .fixed_pos(button.left_bottom() + egui::vec2(0.0, 6.0));
    (area, button)
}

fn frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::window(ui.style()).inner_margin(MARGIN)
}

fn draw_panel(
    mut contexts: EguiContexts,
    mut panel: ResMut<ExportPanel>,
    object: Option<Res<OpenObject>>,
    statuses: Query<&PipelineStatus>,
    time: Res<Time<Real>>,
    mut was_open: Local<bool>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let opened = !std::mem::replace(&mut *was_open, panel.stage.is_some());
    if panel.stage.is_none() {
        draw_saved(&ctx, &mut panel, time.delta_secs());
        return Ok(());
    }
    if opened {
        // The keys are this panel's now, not the script's.
        ctx.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
    }
    // A key pressed on a button is that button's, and one pressed in a dialog over this the
    // dialog's.
    let under = dialog::is_open(&ctx);
    let enter = !under
        && ctx.memory(|memory| memory.focused().is_none())
        && ctx.input(|input| input.key_pressed(egui::Key::Enter));
    let escape = !under && ctx.input(|input| input.key_pressed(egui::Key::Escape));
    // A click or Escape while a list is open closes the list.
    let list_open = ctx.any_popup_open();

    let panel = &mut *panel;
    let doing = match &panel.stage {
        Some(Stage::Picking { .. }) => Some("Choose where to save…"),
        Some(Stage::Settling { .. }) if !statuses.iter().all(PipelineStatus::is_settled) => {
            Some("Waiting for the steps…")
        }
        Some(Stage::Settling { .. } | Stage::Reading(_) | Stage::Writing(_)) => Some("Saving…"),
        _ => None,
    };
    let ready = doing.is_none() && object.is_some();
    let (area, button) = area(&ctx, "export");
    let shown = area.show(&ctx, |ui| {
        frame(ui)
            .show(ui, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing.y = GAP;
                ui.add_enabled_ui(doing.is_none(), |ui| {
                    format_cards(ui, &mut panel.format);
                    if panel.format == Format::Slices {
                        slice_kinds(ui, &mut panel.slices);
                    }
                    let about = about(panel.format, panel.slices);
                    ui.label(egui::RichText::new(about).color(QUIET));
                });
                if let Some(error) = &panel.error {
                    ui.colored_label(FAILED, error.to_string());
                }
                let text = match (doing, &object, panel.format) {
                    (Some(doing), ..) => doing,
                    (None, None, _) => "No object is open",
                    (None, _, Format::Mesh(MeshFormat::Stl)) => "Export STL…",
                    (None, _, Format::Mesh(MeshFormat::Obj)) => "Export OBJ…",
                    (None, _, Format::Slices) => "Export slices…",
                };
                main_button(ui, text, ready)
            })
            .inner
    });
    let export = shown.inner || (ready && enter);
    // The button in the top bar closes the panel by itself.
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

/// What a file of `format` is for, or what its images of `slices` show.
fn about(format: Format, slices: SliceKind) -> &'static str {
    match format {
        Format::Mesh(MeshFormat::Stl) => "A mesh for slicers and 3D printing.",
        Format::Mesh(MeshFormat::Obj) => "A mesh for modelling, such as in Blender.",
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

/// The formats side by side, each an icon over its name.
fn format_cards(ui: &mut egui::Ui, picked: &mut Format) {
    const CARDS: [(Format, Icon, &str); 3] = [
        (Format::Mesh(MeshFormat::Stl), Icon::StlMesh, "STL"),
        (Format::Mesh(MeshFormat::Obj), Icon::ObjMesh, "OBJ"),
        (Format::Slices, Icon::Slices, "PNG slices"),
    ];
    const BETWEEN: f32 = 8.0;
    let width = (WIDTH - 2.0 * BETWEEN) / 3.0;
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
            let accent = ui.visuals().selection;
            // Outlined, as the button under them is the one filled.
            let (fill, stroke, color) = if *picked == format {
                let outline = egui::Stroke::new(1.5, accent.stroke.color);
                (
                    accent.bg_fill.gamma_multiply(0.45),
                    outline,
                    accent.stroke.color,
                )
            } else {
                (look.weak_bg_fill, look.bg_stroke, look.text_color())
            };
            let painter = ui.painter();
            painter.rect(rect, ROUNDING, fill, stroke, egui::StrokeKind::Inside);
            for (up, size, text) in [(9.0, 24.0, icon.glyph()), (-18.0, 13.0, name)] {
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

/// What slices show, as a list to pick from.
fn slice_kinds(ui: &mut egui::Ui, picked: &mut SliceKind) {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 28.0;
        egui::ComboBox::from_id_salt("slice kind")
            .width(WIDTH)
            .selected_text(picked.name())
            .show_ui(ui, |ui| {
                for kind in SliceKind::iter() {
                    ui.selectable_value(picked, kind, kind.name());
                }
            });
    });
}

/// The one button that acts, as wide as the panel. Gives whether it was clicked.
fn main_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let look = ui.visuals().selection;
    let button = egui::Button::new(
        egui::RichText::new(text)
            .size(14.0)
            .color(look.stroke.color),
    )
    .fill(look.bg_fill)
    .corner_radius(ROUNDING)
    .min_size(egui::vec2(WIDTH, 34.0));
    ui.vertical_centered_justified(|ui| ui.add_enabled(enabled, button).clicked())
        .inner
}

/// Notes what was last saved, where the panel was, for [`SAVED_SECONDS`].
fn draw_saved(ctx: &egui::Context, panel: &mut ExportPanel, frame_seconds: f32) {
    let Some(saved) = &mut panel.saved else {
        return;
    };
    saved.left -= frame_seconds.min(LONGEST_FRAME);
    if saved.left < 0.0 {
        panel.saved = None;
        return;
    }
    area(ctx, "saved").0.show(ctx, |ui| {
        frame(ui).show(ui, |ui| {
            // The panel's width and two lines, however long the names are.
            ui.set_width(WIDTH);
            ui.horizontal(|ui| {
                let done = egui::RichText::new(Icon::Done.glyph()).size(18.0);
                ui.label(done.color(ui.visuals().hyperlink_color));
                let what = format!("Saved {}", saved.what);
                ui.add(egui::Label::new(egui::RichText::new(&what).strong()).truncate())
                    .on_hover_text(what);
            });
            let folder = files::place(&saved.folder);
            ui.add(egui::Label::new(egui::RichText::new(&folder).color(QUIET)).truncate())
                .on_hover_text(folder);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Else it would come back once the panel closes, as if of an export that failed since.
    #[test]
    fn opening_the_panel_drops_the_note_of_the_last_export() {
        let mut app = App::new();
        app.add_message::<Action>()
            .insert_resource(ExportPanel {
                saved: saved(Outcome::Written {
                    dir: PathBuf::new(),
                    files: Vec::new(),
                }),
                ..default()
            })
            .add_systems(Update, open_panel);
        app.world_mut().write_message(Action::Export);
        app.update();
        let panel = app.world().resource::<ExportPanel>();
        assert!(panel.stage.is_some());
        assert!(panel.saved.is_none());
    }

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
            let request = mesh_request(&dir.join(picked), MeshFormat::Stl);
            let expected = ExportRequest {
                dir: Some(dir.clone()),
                name: Some(name.into()),
                kind: ExportKind::Mesh(MeshFormat::Stl),
            };
            assert_eq!(request, Ok(expected), "{picked}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The system's dialog asks before replacing the file picked, and only that one.
    #[test]
    fn a_file_the_dialog_did_not_name_is_not_replaced() {
        let dir = folder("export-replaces");
        std::fs::write(dir.join("cow.stl"), "").unwrap();
        assert!(mesh_request(&dir.join("cow.stl"), MeshFormat::Stl).is_ok());
        assert!(mesh_request(&dir.join("cow"), MeshFormat::Stl).is_err());
        assert!(mesh_request(&dir.join("cow"), MeshFormat::Obj).is_ok());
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
