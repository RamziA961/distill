//! The dialog for the model's size in reality. The user types one side, and the other two
//! follow, because the model keeps its shape.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_bevy::{FieldAt, Pipeline, SdfPipeline};
use distill_core::{LengthUnit, ModelUnit};
use distill_protocol::{Command, Side};

use crate::{
    action::Action,
    command::RunCommand,
    lengths::{self, Lengths},
    measure::ModelTotals,
    object::{ModelSize, OpenObject, along},
    ui::{
        dialog,
        length_field::length_field,
        theme::{self, Button, space},
    },
};

/// The width of the list of units, in logical pixels.
const UNIT_WIDTH: f32 = 48.0;

pub(super) struct SizePlugin;

impl Plugin for SizePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Dialog>()
            .init_resource::<SizeLabel>()
            .add_systems(Update, (open, label))
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

/// The dialog while it is open.
#[derive(Resource, Default)]
struct Dialog(Option<Edit>);

struct Edit {
    /// The model that this edit is for, and what the length of its unit was when it began.
    of: (Entity, Option<ModelUnit>),
    /// The side that was typed last, and its size in `unit`, exactly as it was typed. The other
    /// sides follow from it.
    typed: Option<(Side, f64)>,
    unit: LengthUnit,
}

impl Edit {
    fn of(object: &OpenObject) -> Self {
        Self::new(object.model(), object.model_unit())
    }

    fn new(model: Entity, model_unit: Option<ModelUnit>) -> Self {
        Self {
            of: (model, model_unit),
            typed: None,
            unit: model_unit.map_or_else(LengthUnit::default, ModelUnit::unit),
        }
    }

    /// Starts again if something else, such as an agent, has opened another model or changed the
    /// size meanwhile. What was typed was not meant for that.
    fn follow(&mut self, now: Self) {
        if self.of != now.of {
            *self = now;
        }
    }

    /// How many of `unit` one model unit is, for a model with these `sides`. Until there is a
    /// size, this is 1, so that the fields show the model's own numbers.
    fn length(&self, sides: Vec3) -> f64 {
        match (self.typed, self.of.1) {
            (Some((side, size)), _) => size / f64::from(along(sides, side)),
            (None, Some(before)) => {
                f64::from(before.millimetres()) / f64::from(self.unit.millimetres())
            }
            (None, None) => 1.0,
        }
    }

    /// Shows the size in `unit`. The size stays the same if there is one. If not, the model's
    /// numbers stay, as this is how the user says which unit the mesh was made in.
    fn change_unit(&mut self, unit: LengthUnit) {
        if let Some((_, size)) = &mut self.typed {
            let factor = f64::from(self.unit.millimetres()) / f64::from(unit.millimetres());
            *size = lengths::rounded(*size * factor, 6);
        }
        self.unit = unit;
    }

    /// The command that gives a model with these `sides` the size that is shown.
    fn command(&self, sides: Vec3) -> Command {
        let (side, size) = self.typed.unwrap_or_else(|| {
            let longest = f64::from(sides.max_element());
            (Side::Longest, longest * self.length(sides))
        });
        Command::SetSize {
            size: Some(size as f32),
            unit: Some(lengths::for_client(self.unit)),
            side: Some(side),
        }
    }
}

/// The model's size as the top bar shows it, such as "80 × 25.4 × 3.2 mm". There is none while
/// the model has no size, is empty or has not been measured yet.
#[derive(Resource, Default)]
pub(super) struct SizeLabel(Option<(Entity, String)>);

impl SizeLabel {
    pub(super) fn text(&self) -> Option<&str> {
        self.0.as_ref().map(|(_, text)| text.as_str())
    }
}

/// Keeps the label up to date. The old size stays while the model is measured again, so that
/// the top bar does not flicker.
fn label(
    mut label: ResMut<SizeLabel>,
    object: Option<Res<OpenObject>>,
    pipelines: Res<Assets<Pipeline>>,
    targets: Query<&SdfPipeline>,
    totals: Res<ModelTotals>,
    mut size: ModelSize,
) {
    let object = object.filter(|object| object.model_unit().is_some());
    let Some(object) = object else {
        label.0 = None;
        return;
    };
    let model = object.model();
    label.0.take_if(|(of, _)| *of != model);
    let previews_step = (targets.get(model)).is_ok_and(|target| target.preview.is_some());
    let sides = if previews_step {
        // What is shown is not the result, so the result has to be measured by itself.
        let Some(pipeline) = object.pipeline(&pipelines) else {
            return;
        };
        match size.sides(&object, &pipeline.steps) {
            Err(error) if error.is_not_ready() => return,
            sides => sides.ok(),
        }
    } else {
        // The result is read anyway, for the key in the 3D view.
        match totals.totals {
            Some(found) if totals.of == Some((model, FieldAt::Result)) => {
                found.bounds.map(|bounds| bounds.extent())
            }
            _ => return,
        }
    };
    let lengths = Lengths::new(object.model_unit());
    label.0 = sides.map(|sides| (model, lengths.sides(&sides.to_array())));
}

fn open(
    mut actions: MessageReader<Action>,
    mut dialog: ResMut<Dialog>,
    object: Option<Res<OpenObject>>,
) {
    if actions.read().any(|action| *action == Action::Size)
        && let Some(object) = object
    {
        dialog.0 = Some(Edit::of(&object));
    }
}

fn draw(
    mut contexts: EguiContexts,
    mut dialog: ResMut<Dialog>,
    object: Option<Res<OpenObject>>,
    pipelines: Res<Assets<Pipeline>>,
    mut size: ModelSize,
    mut commands: MessageWriter<RunCommand>,
) -> Result {
    let Some(edit) = &mut dialog.0 else {
        return Ok(());
    };
    let Some(object) = object else {
        dialog.0 = None;
        return Ok(());
    };
    let Some(pipeline) = object.pipeline(&pipelines) else {
        dialog.0 = None;
        return Ok(());
    };
    edit.follow(Edit::of(&object));
    let sides = size
        .sides_to_set(&object, &pipeline.steps)
        .map_err(|error| match error.is_not_ready() {
            true => "Measuring the model…".to_string(),
            false => error.to_string(),
        });
    let ctx = contexts.ctx_mut()?;
    let (chosen, left) = dialog::modal(ctx, "size", |ui, on_top| {
        contents(ui, edit, &sides, object.model_unit().is_some(), on_top)
    });
    if left || chosen.is_some() {
        dialog.0 = None;
    }
    commands.write_batch(chosen.map(RunCommand));
    Ok(())
}

/// Draws the dialog for a model with these `sides`, in model units, or why they are not known.
/// Returns the command that was chosen. The keys only count while the dialog is `on_top`.
fn contents(
    ui: &mut egui::Ui,
    edit: &mut Edit,
    sides: &Result<Vec3, String>,
    is_set: bool,
    on_top: bool,
) -> Option<Command> {
    ui.set_width(dialog::WIDTH);
    theme::spaced(ui);
    theme::title(ui, "Size");
    theme::quiet(
        ui,
        "Exported meshes have this size. The model keeps its shape.",
    );
    ui.add_space(space::MEDIUM);
    // Enter opens the list of units and chooses from it, so it is not always for the dialog.
    let in_list = match sides {
        Ok(sides) => fields(ui, edit, *sides),
        Err(why) => {
            theme::quiet(ui, why);
            false
        }
    };
    if !is_set {
        theme::quiet(ui, "No size is set, so meshes are exported in model units.");
    }
    ui.add_space(space::MEDIUM);
    let enter = on_top && !in_list && ui.input(|input| input.key_pressed(egui::Key::Enter));
    dialog::button_row(ui, |ui| {
        let set = ui.add(Button::primary("Set size")).clicked() || enter;
        if is_set && ui.add(Button::secondary("Remove size")).clicked() {
            return Some(Command::SetSize {
                size: None,
                unit: None,
                side: None,
            });
        }
        let sides = sides.as_ref().ok().filter(|_| set)?;
        Some(edit.command(*sides))
    })
}

/// A field for each side, and the list of units that they can be in. If one side is typed, the
/// others follow. Returns whether the keys are meant for the list.
fn fields(ui: &mut egui::Ui, edit: &mut Edit, sides: Vec3) -> bool {
    // Choosing a unit closes the list, so whether it is open has to be asked before.
    let is_open = egui::Popup::is_any_open(ui.ctx());
    ui.horizontal(|ui| {
        for (name, side) in [("X", Side::X), ("Y", Side::Y), ("Z", Side::Z)] {
            let across = f64::from(along(sides, side));
            let shown = match edit.typed {
                Some((typed, size)) if typed == side => size,
                _ => lengths::rounded(across * edit.length(sides), 4),
            };
            // The limits of a side follow from those of a model unit.
            let limit = |unit: &f32| across * f64::from(*unit) / f64::from(edit.unit.millimetres());
            let range = ModelUnit::MILLIMETRES;
            let label = ui.label(name);
            let range = limit(range.start())..=limit(range.end());
            let (field, typed) = length_field(ui, shown, range, "");
            field.labelled_by(label.id);
            if let Some(size) = typed {
                edit.typed = Some((side, size));
            }
        }
        let mut unit = edit.unit;
        let list = egui::ComboBox::from_id_salt("unit")
            .selected_text(unit.symbol())
            .width(UNIT_WIDTH)
            .show_ui(ui, |ui| {
                for one in LengthUnit::ALL {
                    ui.selectable_value(&mut unit, one, one.name());
                }
            });
        if unit != edit.unit {
            edit.change_unit(unit);
        }
        is_open || list.response.has_focus()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDES: Vec3 = Vec3::new(2.0, 4.0, 1.0);

    fn inches(length: f32) -> Option<ModelUnit> {
        Some(ModelUnit::new(length, LengthUnit::Inches).unwrap())
    }

    #[test]
    fn another_unit_keeps_a_size_that_is_set_and_the_numbers_of_one_that_is_not() {
        let mut set = Edit::new(Entity::PLACEHOLDER, inches(2.0));
        set.change_unit(LengthUnit::Millimetres);
        assert!((set.length(SIDES) - 50.8).abs() < 1e-4);
        let mut typed = Edit::new(Entity::PLACEHOLDER, None);
        typed.typed = Some((Side::X, 50.8));
        typed.change_unit(LengthUnit::Inches);
        assert_eq!(typed.typed, Some((Side::X, 2.0)));
        let mut unset = Edit::new(Entity::PLACEHOLDER, None);
        unset.change_unit(LengthUnit::Inches);
        assert_eq!(unset.length(SIDES), 1.0);
    }

    #[test]
    fn a_typed_side_stays_as_it_is_when_the_shape_changes() {
        let mut edit = Edit::new(Entity::PLACEHOLDER, None);
        edit.typed = Some((Side::X, 80.0));
        assert_eq!(edit.length(SIDES), 40.0);
        assert_eq!(edit.length(2.0 * SIDES), 20.0);
        let Command::SetSize { size, side, .. } = edit.command(2.0 * SIDES) else {
            panic!("another command");
        };
        assert_eq!((size, side), (Some(80.0), Some(Side::X)));
    }

    #[test]
    fn what_was_typed_is_dropped_if_the_model_or_its_size_changes_elsewhere() {
        let model = Entity::from_raw_u32(1).unwrap();
        let other = Entity::from_raw_u32(2).unwrap();
        for (now, is_dropped) in [
            ((model, None), false),
            ((model, inches(2.0)), true),
            ((other, None), true),
        ] {
            let mut edit = Edit::new(model, None);
            edit.typed = Some((Side::X, 80.0));
            edit.follow(Edit::new(now.0, now.1));
            assert_eq!(edit.typed.is_none(), is_dropped, "{now:?}");
        }
    }
}
