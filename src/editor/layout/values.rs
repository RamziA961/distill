//! The selected step's values: a field for each parameter its script declares, to drag or
//! type in. A change is written into the script, the only place a value is kept.

use bevy::asset::AssetId;
use bevy_egui::egui;
use distill_bevy::ScriptSource;
use distill_gpu::{Parameter, ParameterType};
use distill_protocol::NewValue;

use crate::{command::Command, ready_made::in_words};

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

/// Draws the values of step `index`, whose script has `parameters` as its text is now: read
/// from what last compiled, a value dragged back would be taken for one that never left. The
/// model is `longest` along its longest side.
pub(super) fn values(
    ui: &mut egui::Ui,
    index: usize,
    script: AssetId<ScriptSource>,
    parameters: &[Parameter],
    longest: f32,
) -> Edited {
    let mut edited = Edited::default();
    for parameter in parameters {
        let name = &parameter.name;
        // Fields of their own for each script, so text typed for one is not left for the next.
        ui.push_id((script, name), |ui| {
            row(ui, name, parameter.about.as_deref(), |ui| {
                if let Some(text) = &parameter.formula {
                    formula(ui, text);
                    return;
                }
                let (value, dragged) = field(ui, parameter, longest);
                if let Some(value) = value {
                    let name = name.clone();
                    edited.command = Some(Command::SetValue {
                        values: vec![NewValue {
                            step: index,
                            name,
                            value,
                        }],
                    });
                }
                edited.dragging |= dragged;
            });
        });
    }
    edited
}

/// What a parameter is worked out from, which only the script changes.
fn formula(ui: &mut egui::Ui, text: &str) {
    ui.add_enabled(false, egui::Button::new(text).truncate())
        .on_disabled_hover_text(format!(
            "Worked out by the script as {text}. Change it there"
        ));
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

/// A field for `parameter`, or a list of its choices if it has any: the value it was changed
/// to by the user, and whether it is being dragged. One the script has and the parameter
/// does not take is shown as it is: that is the script's to mend.
fn field(ui: &mut egui::Ui, parameter: &Parameter, longest: f32) -> (Option<f64>, bool) {
    let shown = parameter.default;
    let hint = match shown {
        Some(_) => "Drag, or click to type",
        None => "The step needs a value for this: drag, or click to type",
    };
    if parameter.ty == ParameterType::Bool {
        let mut on = shown.is_some_and(|value| value != 0.0);
        let changed = ui.checkbox(&mut on, "").changed();
        return (changed.then_some(f64::from(u8::from(on))), false);
    }
    if !parameter.choices.is_empty() {
        return (choice(ui, parameter, shown), false);
    }
    // How large the value was as its drag began: following it, a drag towards 0 would slow
    // down and never get there.
    let size_id = ui.id().with("size");
    let dragged_from = ui.data(|data| data.get_temp::<f64>(size_id));
    let size = dragged_from.unwrap_or_else(|| drag_size(shown.unwrap_or(0.0), longest));
    let mut value = shown.unwrap_or(0.0);
    let field = egui::DragValue::new(&mut value)
        .update_while_editing(false)
        .clamp_existing_to_range(false);
    let field = match parameter.ty {
        ParameterType::F32 => field
            .speed(size * DRAG_RATE)
            .range(f64::from(f32::MIN)..=f64::from(f32::MAX)),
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
    ui.data_mut(|data| {
        if response.dragged() {
            data.insert_temp(size_id, size);
        } else {
            data.remove_temp::<f64>(size_id);
        }
    });
    let value = match parameter.ty {
        ParameterType::F32 => value,
        ParameterType::I32 | ParameterType::U32 | ParameterType::Bool => value.round(),
    };
    (
        (response.changed() && Some(value) != shown).then_some(value),
        response.dragged(),
    )
}

/// How large to take `value` as for a drag to change it by a part of that. One that is
/// nothing, or next to it beside a model `longest` along its longest side, says nothing of how
/// large it is to be: a tenth of the model, or 1 where that is less, as not all are lengths.
fn drag_size(value: f64, longest: f32) -> f64 {
    let usual = (f64::from(longest) / 10.0).min(1.0);
    let value = value.abs();
    if value < usual / 100.0 { usual } else { value }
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
    use bevy::utils::default;

    use super::*;

    fn parameter(name: &str, ty: ParameterType, default: Option<f64>) -> Parameter {
        Parameter {
            name: name.into(),
            ty,
            default,
            formula: None,
            required: default.is_none(),
            choices: Vec::new(),
            about: None,
        }
    }

    /// The values that pressing at `from`, moving to `to` over a few frames and letting go
    /// give `parameter`, each taken in before the next frame.
    fn drag(mut parameter: Parameter, from: egui::Pos2, to: egui::Pos2) -> Vec<f64> {
        let ctx = egui::Context::default();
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
        let mut given = Vec::new();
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
                let parameters = std::slice::from_ref(&parameter);
                let edited = values(ui, 2, AssetId::default(), parameters, 2.0);
                command = command.take().or(edited.command);
            });
            // Nothing draws the frame, so its font textures are never uploaded.
            output.textures_delta.clear();
            if let Some(Command::SetValue { values }) = command {
                let [NewValue { step: 2, value, .. }] = values[..] else {
                    panic!("{values:?}");
                };
                parameter.default = Some(value);
                given.push(value);
            }
        }
        given
    }

    /// The field in the first row.
    const FIELD: egui::Pos2 = egui::pos2(205.0, 10.0);

    #[test]
    fn dragging_a_field_changes_the_value() {
        let amount = parameter("amount", ParameterType::F32, Some(0.05));
        let given = drag(amount, FIELD, FIELD + egui::vec2(40.0, 0.0));
        assert!(given.len() > 1, "it changes as it is dragged");
        let last = given.last().unwrap();
        assert!(*last > 0.05 && *last < 0.15, "{last}");
    }

    #[test]
    fn a_value_is_dragged_past_nought() {
        let amount = parameter("amount", ParameterType::F32, Some(0.05));
        let given = drag(amount, FIELD, FIELD - egui::vec2(180.0, 0.0));
        let last = given.last().unwrap();
        assert!(*last < 0.0 && *last > -0.1, "{given:?}");
    }

    #[test]
    fn a_whole_parameter_is_only_given_whole_numbers_in_its_range() {
        for dx in [20.0, -140.0] {
            let count = parameter("count", ParameterType::U32, Some(3.0));
            let given = drag(count, FIELD, FIELD + egui::vec2(dx, 0.0));
            assert!(!given.is_empty());
            for value in given {
                assert!(ParameterType::U32.accepts(value), "{value}");
            }
        }
    }

    #[test]
    fn a_click_alone_changes_nothing() {
        let amount = parameter("amount", ParameterType::F32, None);
        assert!(drag(amount, FIELD, FIELD).is_empty());
    }

    #[test]
    fn a_value_the_script_has_wrong_is_left_to_it() {
        for (ty, value) in [
            (ParameterType::U32, -1.0),
            (ParameterType::U32, 0.5),
            (ParameterType::I32, 3e9),
            (ParameterType::F32, 1e39),
            (ParameterType::Bool, 2.0),
        ] {
            let away = FIELD + egui::vec2(0.0, 100.0);
            let given = drag(parameter("amount", ty, Some(value)), away, away);
            assert!(given.is_empty(), "{value} became {given:?}");
        }
    }

    #[test]
    fn a_drag_from_nought_suits_the_models_size() {
        assert_eq!(drag_size(0.0, 0.15), drag_size(1e-7, 0.15));
        assert!((0.01..0.05).contains(&drag_size(0.0, 0.15)));
        assert_eq!(drag_size(0.0, 200.0), 1.0);
        assert_eq!(drag_size(-0.03, 10.0), 0.03);
    }

    #[test]
    fn a_formula_is_not_dragged() {
        let mut amount = parameter("amount", ParameterType::F32, None);
        amount.formula = Some("a * 2.0".into());
        assert!(drag(amount, FIELD, FIELD + egui::vec2(20.0, 0.0)).is_empty());
    }
}
