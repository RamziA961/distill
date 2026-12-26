//! The selected step's values: a field for each parameter its script declares, to drag or
//! type in, and a button to go back to the script's own.

use bevy_egui::egui;
use distill_bevy::StepScript;
use distill_gpu::{Parameter, ParameterType};

use crate::{command::Command, editor::icon::Icon, ready_made::in_words};

/// How much of itself a value changes by for each pixel dragged, as models come in any
/// units.
const DRAG_RATE: f64 = 0.01;

/// How much a whole number changes by for each pixel dragged.
const WHOLE_DRAG_RATE: f64 = 0.1;

/// What was done to a step's values this frame.
#[derive(Default)]
pub(super) struct Edited {
    pub(super) command: Option<Command>,
    /// Whether a value is being dragged, though it may not have changed.
    pub(super) dragging: bool,
}

/// Draws the values of step `index`, which runs `script` with `parameters`.
pub(super) fn values(
    ui: &mut egui::Ui,
    index: usize,
    script: &StepScript,
    parameters: &[Parameter],
) -> Edited {
    let mut edited = Edited::default();
    let mut set = |name: &str, value| {
        edited.command = Some(Command::SetValue {
            step: index,
            name: name.to_string(),
            value,
        });
    };
    for parameter in parameters {
        let name = &parameter.name;
        let given = script.values.iter().find(|(given, _)| given == name);
        let given = given.map(|(_, value)| *value);
        // Fields of their own for each script, so text typed for one is not left for the next.
        ui.push_id((script.source.id(), name), |ui| {
            row(ui, name, parameter.about.as_deref(), |ui| {
                if drop_button(
                    ui,
                    Icon::Reset,
                    "Back to the script's own value",
                    given.is_some(),
                ) {
                    set(name, None);
                }
                let (value, dragged) = field(ui, parameter, given);
                if value.is_some() {
                    set(name, value);
                }
                edited.dragging |= dragged;
            });
        });
    }
    // Left from a parameter since renamed or taken out of the script.
    for (name, _) in &script.values {
        if !parameters.iter().any(|parameter| parameter.name == *name) {
            row(ui, name, None, |ui| {
                if drop_button(ui, Icon::Remove, "Remove this value", true) {
                    set(name, None);
                }
                ui.weak("not in the script");
            });
        }
    }
    edited
}

/// A row for the parameter `name`, telling `about` it if there is more to say, with `contents`
/// laid out from the right.
fn row(ui: &mut egui::Ui, name: &str, about: Option<&str>, contents: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            contents(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let label = ui.add(egui::Label::new(name).truncate());
                if let Some(about) = about {
                    label.on_hover_text(about);
                }
            });
        });
    });
}

/// A button to drop a value, keeping its place while there is none to drop.
fn drop_button(ui: &mut egui::Ui, icon: Icon, hint: &str, given: bool) -> bool {
    let button = egui::Button::new(icon.glyph()).small();
    ui.add_visible(given, button).on_hover_text(hint).clicked()
}

/// A field for `parameter`, whose step gives it `given`, or a list of its choices if it has
/// any: the value it was changed to, and
/// whether it is being dragged.
fn field(ui: &mut egui::Ui, parameter: &Parameter, given: Option<f64>) -> (Option<f64>, bool) {
    let shown = given.or(parameter.default);
    let hint = match (shown, parameter.required) {
        (Some(_), _) => "Drag, or click to type",
        (None, true) => "The step needs a value for this: drag, or click to type",
        (None, false) => "Worked out by the script. Drag, or click to type, to set it",
    };
    if parameter.ty == ParameterType::Bool {
        let mut on = shown.is_some_and(|value| value != 0.0);
        let changed = ui.checkbox(&mut on, "").changed();
        return (changed.then_some(f64::from(u8::from(on))), false);
    }
    if !parameter.choices.is_empty() {
        return (choice(ui, parameter, shown), false);
    }
    let mut value = shown.unwrap_or(0.0);
    let field = egui::DragValue::new(&mut value).update_while_editing(false);
    let field = match parameter.ty {
        ParameterType::F32 => {
            let size = (shown.unwrap_or(0.0).abs()).max(parameter.default.unwrap_or(0.0).abs());
            let size = if size > 0.0 { size } else { 1.0 };
            field
                .speed(size * DRAG_RATE)
                .range(f64::from(f32::MIN)..=f64::from(f32::MAX))
        }
        ParameterType::I32 => field
            .speed(WHOLE_DRAG_RATE)
            .fixed_decimals(0)
            .range(f64::from(i32::MIN)..=f64::from(i32::MAX)),
        ParameterType::U32 | ParameterType::Bool => field
            .speed(WHOLE_DRAG_RATE)
            .fixed_decimals(0)
            .range(0.0..=f64::from(u32::MAX)),
    };
    let field = match shown {
        Some(_) => field,
        None => field.custom_formatter(|_, _| "–".to_string()),
    };
    let response = ui.add(field).on_hover_text(hint);
    let value = match parameter.ty {
        ParameterType::F32 => value,
        ParameterType::I32 | ParameterType::U32 | ParameterType::Bool => value.round(),
    };
    (
        (response.changed() && Some(value) != given).then_some(value),
        response.dragged(),
    )
}

/// A list of the choices `parameter` has, the place of one in it being the value: the one
/// picked, if another was.
fn choice(ui: &mut egui::Ui, parameter: &Parameter, shown: Option<f64>) -> Option<f64> {
    let choices = &parameter.choices;
    let value = |index: usize| index as f64;
    let named = (0..choices.len()).find(|index| shown == Some(value(*index)));
    let text = match (named, shown) {
        (Some(index), _) => in_words(&choices[index]),
        (None, Some(other)) => other.to_string(),
        (None, None) => "–".to_string(),
    };
    let mut picked = None;
    egui::ComboBox::from_id_salt(&parameter.name)
        .selected_text(text)
        .show_ui(ui, |ui| {
            for (index, choice) in choices.iter().enumerate() {
                let current = named == Some(index);
                if ui.selectable_label(current, in_words(choice)).clicked() && !current {
                    picked = Some(value(index));
                }
            }
        });
    picked
}

#[cfg(test)]
mod tests {
    use bevy::{asset::Handle, utils::default};

    use super::*;

    fn parameter(name: &str, ty: ParameterType, default: Option<f64>) -> Parameter {
        Parameter {
            name: name.into(),
            ty,
            default,
            required: false,
            choices: Vec::new(),
            about: None,
        }
    }

    /// The commands that pressing at `from`, moving to `to` over a few frames and letting go
    /// send for a step with `given` values, each taken in before the next frame.
    fn drag(
        parameters: &[Parameter],
        given: &[(&str, f64)],
        from: egui::Pos2,
        to: egui::Pos2,
    ) -> (Vec<Command>, StepScript) {
        let ctx = egui::Context::default();
        let mut script = StepScript {
            source: Handle::default(),
            values: given.iter().map(|(n, v)| (n.to_string(), *v)).collect(),
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: default(),
        };
        let mut frames = vec![
            vec![],
            vec![egui::Event::PointerMoved(from)],
            vec![button(from, true)],
        ];
        frames.extend((1..=5).map(|n| {
            let along = from + (to - from) * n as f32 / 5.0;
            vec![egui::Event::PointerMoved(along)]
        }));
        frames.push(vec![button(to, false)]);
        let mut commands = Vec::new();
        for events in frames {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(230.0, 300.0),
                )),
                ..default()
            };
            let mut command = None;
            let mut output = ctx.run_ui(input, |ui| {
                command = command
                    .take()
                    .or(values(ui, 2, &script, parameters).command);
            });
            // Nothing draws the frame, so its font textures are never uploaded.
            output.textures_delta.clear();
            if let Some(Command::SetValue { name, value, .. }) = &command {
                script.values.retain(|(given, _)| given != name);
                script
                    .values
                    .extend(value.map(|value| (name.clone(), value)));
            }
            commands.extend(command);
        }
        (commands, script)
    }

    /// The field, left of the button that resets it, in the first row.
    const FIELD: egui::Pos2 = egui::pos2(180.0, 10.0);

    #[test]
    fn dragging_a_field_changes_the_steps_value() {
        let amount = [parameter("amount", ParameterType::F32, Some(0.05))];
        let (commands, script) = drag(&amount, &[], FIELD, FIELD + egui::vec2(40.0, 0.0));
        assert!(commands.len() > 1, "it changes as it is dragged");
        let [(name, value)] = &script.values[..] else {
            panic!("{:?}", script.values);
        };
        assert_eq!(name, "amount");
        assert!(*value > 0.05 && *value < 0.15, "{value}");
    }

    #[test]
    fn a_whole_parameter_is_only_given_whole_numbers_in_its_range() {
        let count = [parameter("count", ParameterType::U32, Some(3.0))];
        for dx in [47.0, -140.0] {
            let (_, script) = drag(&count, &[], FIELD, FIELD + egui::vec2(dx, 0.0));
            let (_, value) = &script.values[0];
            assert!(ParameterType::U32.accepts(*value), "{value}");
        }
    }

    #[test]
    fn a_click_alone_changes_nothing() {
        let amount = [parameter("amount", ParameterType::F32, None)];
        assert!(drag(&amount, &[], FIELD, FIELD).0.is_empty());
    }
}
