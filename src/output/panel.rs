//! The Export panel, under its button in the top bar: picks a format, asks the system's file
//! dialog where to write, and notes what was saved. The export itself is a command, as any other client's is.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_bevy::PipelineStatus;
use distill_protocol::{MeshFormat, SliceKind};
use strum::IntoEnumIterator;

use super::snapshot::file_tag;
use crate::{
    command::{self, Command, CommandError, Outcome, run_sent},
    editor::Icon,
    file_dialog::{Picking, starting_in},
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
            .add_systems(EguiPrimaryContextPass, draw_panel);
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
            format: Format::Mesh(MeshFormat::Stl),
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
    /// When, in seconds since the app started.
    at: f64,
}

enum Stage {
    /// Picking a format.
    Choosing,
    /// Picking where to write `model`, in the system's dialog.
    Picking { dialog: Picking, model: Entity },
    /// Writing `model` to the path picked, once its steps have settled.
    Writing { path: PathBuf, model: Entity },
}

impl ExportPanel {
    /// Whether the system's dialog is open.
    pub fn is_picking(&self) -> bool {
        matches!(self.stage, Some(Stage::Picking { .. }))
    }

    /// The command that writes the format picked to `path`.
    fn command(&self, path: &Path) -> Result<Command, CommandError> {
        match self.format {
            Format::Mesh(format) => mesh_command(path, format),
            Format::Slices => Ok(Command::ExportSlices {
                dir: Some(path.to_path_buf()),
                kind: Some(self.slices),
                name: None,
            }),
        }
    }
}

/// The command that writes a mesh as `format` to `path`, as picked: its extension may have
/// been left out, or be another format's.
fn mesh_command(path: &Path, format: MeshFormat) -> Result<Command, CommandError> {
    let unusable = || CommandError::new(format!("Cannot write to {}.", path.display()));
    let file = path.file_name().and_then(|name| name.to_str());
    let file = file.ok_or_else(unusable)?;
    let name = match file.rsplit_once('.') {
        Some((name, extension))
            if MeshFormat::iter()
                .any(|format| extension.eq_ignore_ascii_case(format.extension())) =>
        {
            name
        }
        _ => file,
    };
    let written = path.with_file_name(format!("{name}.{}", format.extension()));
    // The dialog asked before replacing the file picked, not this one.
    if written != path && written.exists() {
        return Err(CommandError::new(format!(
            "{} is already there. Pick it to replace it, or give another name.",
            written.file_name().unwrap_or_default().display()
        )));
    }
    Ok(Command::ExportMesh {
        dir: Some(path.parent().ok_or_else(unusable)?.to_path_buf()),
        name: Some(name.to_string()),
        format: Some(format),
    })
}

/// A folder in `parent` that is not there yet: `name`, numbered if it is taken.
fn new_folder(parent: &Path, name: &str) -> PathBuf {
    let numbered = (2..).map(|number| parent.join(format!("{name}-{number}")));
    std::iter::once(parent.join(name))
        .chain(numbered)
        .find(|folder| !folder.exists())
        .expect("some number is free")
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
            panel.stage = Some(Stage::Choosing);
        }
        if slices {
            panel.format = Format::Slices;
        }
    }
}

/// Asks where to write `object`: a file for a mesh, and for slices the folder to put theirs
/// in.
fn open_dialog(panel: &ExportPanel, object: &OpenObject) -> Picking {
    let beside = object.path().and_then(Path::parent);
    let dialog = starting_in(panel.folder.as_deref().or(beside));
    match panel.format {
        Format::Mesh(format) => {
            let extension = format.extension();
            let dialog = dialog
                .add_filter(format.name(), &[extension])
                .set_file_name(format!("{}.{extension}", object.export_name()));
            Picking::new(dialog.save_file())
        }
        Format::Slices => Picking::new(dialog.pick_folder()),
    }
}

/// Goes on to write once the dialog is answered, or back to the panel if it was cancelled.
fn finish_dialog(mut panel: ResMut<ExportPanel>, object: Option<Res<OpenObject>>) {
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
    let (Some(picked), Some(object)) = (answer, object) else {
        panel.stage = Some(Stage::Choosing);
        return;
    };
    let path = match panel.format {
        Format::Mesh(_) => {
            panel.folder = picked.parent().map(Path::to_path_buf);
            picked
        }
        Format::Slices => {
            let name = format!("{}_{}", object.export_name(), file_tag(panel.slices));
            let path = new_folder(&picked, &name);
            panel.folder = Some(picked);
            path
        }
    };
    panel.stage = Some(Stage::Writing { path, model });
}

/// Writes the object where it was asked to go, once its steps have settled.
fn export(world: &mut World) {
    let panel = world.resource::<ExportPanel>();
    let Some(Stage::Writing { path, model }) = &panel.stage else {
        return;
    };
    let is_open = |object: &OpenObject| object.model() == *model;
    let result = if world.get_resource::<OpenObject>().is_some_and(is_open) {
        let command = panel.command(path);
        if !crate::job::settled(world) {
            return;
        }
        command.and_then(|command| command::run(world, command))
    } else {
        // By an agent, or in the window while the steps settled.
        Err(CommandError::new(
            "Nothing was exported: the object was replaced first.",
        ))
    };
    let at = world.resource::<Time<Real>>().elapsed_secs_f64();
    let mut panel = world.resource_mut::<ExportPanel>();
    match result {
        Ok(outcome) => {
            panel.saved = saved(outcome, at);
            panel.stage = None;
        }
        Err(error) => {
            panel.error = Some(error);
            panel.stage = Some(Stage::Choosing);
        }
    }
}

/// What `outcome` says was written, `at` this time.
fn saved(outcome: Outcome, at: f64) -> Option<Saved> {
    let (what, folder) = match outcome {
        Outcome::Written { dir, files } => {
            let names = files.iter().filter_map(|file| file.file_name()?.to_str());
            (names.collect::<Vec<_>>().join(", "), dir)
        }
        Outcome::Slices { dir, count: 1 } => ("1 image".to_string(), dir),
        Outcome::Slices { dir, count } => (format!("{count} images"), dir),
        _ => return None,
    };
    Some(Saved { what, folder, at })
}

/// The panel's width, in logical pixels, within its margins.
const WIDTH: f32 = 272.0;
/// The space around what is in the panel, and between its parts.
const MARGIN: i8 = 14;
const GAP: f32 = 12.0;
const ROUNDING: u8 = 6;
/// Text that explains, still easy to read on the panel.
const QUIET: egui::Color32 = egui::Color32::from_gray(150);
const FAILED: egui::Color32 = egui::Color32::from_rgb(240, 120, 105);
/// How long what was saved is shown, in seconds.
const SAVED_SECONDS: f64 = 5.0;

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
        draw_saved(&ctx, &mut panel, time.elapsed_secs_f64());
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
    // A key pressed on a button is that button's.
    let enter = ctx.memory(|memory| memory.focused().is_none())
        && ctx.input(|input| input.key_pressed(egui::Key::Enter));
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    // A click or Escape while a list is open closes the list.
    let list_open = ctx.any_popup_open();

    let panel = &mut *panel;
    let doing = match &panel.stage {
        Some(Stage::Picking { .. }) => Some("Choose where to save…"),
        Some(Stage::Writing { .. }) if !statuses.iter().all(PipelineStatus::is_settled) => {
            Some("Waiting for the steps…")
        }
        Some(Stage::Writing { .. }) => Some("Saving…"),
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
fn draw_saved(ctx: &egui::Context, panel: &mut ResMut<ExportPanel>, now: f64) {
    let Some(saved) = &panel.saved else {
        return;
    };
    if now - saved.at > SAVED_SECONDS {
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
            let folder = saved.folder.display().to_string();
            ui.add(egui::Label::new(egui::RichText::new(&folder).color(QUIET)).truncate())
                .on_hover_text(folder);
        });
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
            let command = mesh_command(&dir.join(picked), MeshFormat::Stl);
            let expected = Command::ExportMesh {
                dir: Some(dir.clone()),
                name: Some(name.into()),
                format: Some(MeshFormat::Stl),
            };
            assert_eq!(command, Ok(expected), "{picked}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The system's dialog asks before replacing the file picked, and only that one.
    #[test]
    fn a_file_the_dialog_did_not_name_is_not_replaced() {
        let dir = folder("export-replaces");
        std::fs::write(dir.join("cow.stl"), "").unwrap();
        assert!(mesh_command(&dir.join("cow.stl"), MeshFormat::Stl).is_ok());
        assert!(mesh_command(&dir.join("cow"), MeshFormat::Stl).is_err());
        assert!(mesh_command(&dir.join("cow"), MeshFormat::Obj).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn slices_go_in_a_folder_of_their_own() {
        let dir = folder("export-slices");
        assert_eq!(new_folder(&dir, "cow_occ"), dir.join("cow_occ"));
        std::fs::create_dir(dir.join("cow_occ")).unwrap();
        assert_eq!(new_folder(&dir, "cow_occ"), dir.join("cow_occ-2"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
