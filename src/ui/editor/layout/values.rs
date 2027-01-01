//! The values of a step or a module. There is a field to drag or type in for each parameter that
//! its text declares, or for each setting of a built-in step. The values are written into the
//! text, which is the only place where they are stored.

use std::ops::RangeInclusive;

use bevy_egui::egui;
use distill_core::{LengthUnit, ModelUnit};
use distill_protocol::{Command, NewValue};
use distill_script::{Limits, Parameter, ParameterType, ValueUnit};

use crate::{lengths, object::ready_made::in_words};

/// How much a value changes for each pixel dragged, as a fraction of itself, because models come
/// in any units.
const DRAG_RATE: f64 = 0.01;

/// How much a whole number changes for each pixel dragged.
const WHOLE_DRAG_RATE: f64 = 0.1;

/// What the values belong to.
#[derive(Clone, Copy)]
pub(super) enum Owner<'a> {
    /// The step with this number.
    Step(usize),
    /// The module of this name.
    Module(&'a str),
}

/// What the user did to the values in this frame.
#[derive(Default)]
pub(super) struct Edited {
    pub(super) command: Option<Command>,
    /// Whether a value is being dragged, even if it has not changed.
    pub(super) dragging: bool,
}

/// Draws the values of `owner`. `id` distinguishes it from others. The model is `longest` along its
/// longest side, and its units are `model_unit` long.
///
/// The `parameters` of a script or a module must be read from its current text, and not from the
/// version that last compiled. Otherwise, if a value is dragged back to where it was, this would
/// look as if it had never changed.
pub(super) fn values(
    ui: &mut egui::Ui,
    owner: Owner,
    id: impl egui::AsIdSalt + Copy,
    parameters: &[Parameter],
    longest: f32,
    model_unit: Option<ModelUnit>,
) -> Edited {
    let mut edited = Edited::default();
    let any_units = parameters.iter().any(|parameter| parameter.unit.is_some());
    for parameter in parameters {
        let name = &parameter.name;
        // Each owner has fields of its own, so that text typed for one is not still there for the
        // next.
        ui.push_id((id, name), |ui| {
            row(ui, name, parameter.about.as_deref(), |ui| {
                if let Some(text) = &parameter.formula {
                    formula(ui, text);
                    return;
                }
                // The unit is on the right of the field, and the row is filled from there.
                let unit = unit_list(ui, parameter, any_units);
                // Without a new value, the command converts the one it has.
                let (value, dragged) = field(ui, parameter, longest, model_unit);
                if value.is_some() || unit.is_some() {
                    let (step, module) = match owner {
                        Owner::Step(step) => (Some(step), None),
                        Owner::Module(module) => (None, Some(module.to_string())),
                    };
                    edited.command = Some(Command::SetValue {
                        values: vec![NewValue {
                            step,
                            module,
                            name: name.clone(),
                            value,
                            unit: unit.map(lengths::value_unit_for_client),
                        }],
                    });
                }
                edited.dragging |= dragged;
            });
        });
    }
    edited
}

/// The width of the list of units beside a value.
const UNIT_WIDTH: f32 = 54.0;

/// The list of units that the value of `parameter` can be in, if it has one. Returns the unit that
/// the user picked, if it is a different one. If there are `any_units` in the panel, a number
/// without one leaves the same space, so that the fields line up.
fn unit_list(ui: &mut egui::Ui, parameter: &Parameter, any_units: bool) -> Option<ValueUnit> {
    let Some(current) = parameter.unit else {
        let is_number = parameter.choices.is_empty() && parameter.ty != ParameterType::Bool;
        if any_units && is_number {
            ui.add_space(UNIT_WIDTH + ui.spacing().item_spacing.x);
        }
        return None;
    };
    let mut picked = None;
    egui::ComboBox::from_id_salt("unit")
        .width(UNIT_WIDTH)
        .selected_text(current.0.map_or("unit", LengthUnit::symbol))
        .show_ui(ui, |ui| {
            for unit in ValueUnit::all() {
                let name = unit.0.map_or("model units", LengthUnit::name);
                if ui.selectable_label(unit == current, name).clicked() && unit != current {
                    picked = Some(unit);
                }
            }
        })
        .response
        .on_hover_text(match current.0 {
            None => "In model units, so it grows with the model when you change the size",
            Some(_) => "Stays the same when you change the model's size",
        });
    picked
}

/// Shows the formula of a parameter that is computed from others. It can only be changed in the
/// text.
fn formula(ui: &mut egui::Ui, text: &str) {
    ui.add_enabled(false, egui::Button::new(text).truncate())
        .on_disabled_hover_text(format!(
            "Worked out as {text}. Only a change to the text can change it"
        ));
}

/// A row for the parameter `name`, with `contents` placed from the right. If there is more to
/// say about it, pointing at the row shows `about`.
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

/// A field for `parameter`, or a list if it has choices. Returns the value that the user changed
/// it to, and whether it is being dragged. If the text has a value that the parameter does not
/// accept, it is shown as it is, because it has to be corrected in the text.
fn field(
    ui: &mut egui::Ui,
    parameter: &Parameter,
    longest: f32,
    model_unit: Option<ModelUnit>,
) -> (Option<f64>, bool) {
    let shown = parameter.default;
    let hint = match shown {
        Some(_) => "Drag, or click to type",
        None => "This needs a value: drag, or click to type",
    };
    let limits = parameter.limits;
    let hint = match limits.in_words() {
        Some(limits) => format!("{hint}: {limits}"),
        None => hint.to_string(),
    };
    if parameter.ty == ParameterType::Bool {
        let mut on = shown.is_some_and(|value| value != 0.0);
        let changed = ui.checkbox(&mut on, "").changed();
        return (changed.then_some(f64::from(u8::from(on))), false);
    }
    if !parameter.choices.is_empty() {
        return (choice(ui, parameter, shown), false);
    }
    // The size of the value when the drag began. If this followed the value, a drag towards 0
    // would get slower and slower and never arrive.
    let size_id = ui.id().with("size");
    let dragged_from = ui.data(|data| data.get_temp::<f64>(size_id));
    let size = dragged_from.unwrap_or_else(|| {
        // A drag moves the model by as much whatever the unit is.
        let unit = parameter.unit.unwrap_or(ValueUnit::MODEL);
        let factor = unit.in_other(ValueUnit::MODEL, model_unit);
        drag_size(shown.unwrap_or(0.0) * factor, longest) / factor
    });
    // The step for a value that changes in steps.
    let step = match parameter.ty {
        ParameterType::F32 => limits.nudge,
        _ => Some(limits.nudge.unwrap_or(1.0)),
    };
    // An arrow key adds the drag speed. If that is less than a half, rounding would remove it
    // again.
    let is_typing = ui.memory(|memory| memory.has_focus(ui.next_auto_id()));
    let whole_speed = step.unwrap_or(1.0) * if is_typing { 1.0 } else { WHOLE_DRAG_RATE };
    let before = shown.unwrap_or(0.0);
    let mut value = before;
    let field = egui::DragValue::new(&mut value)
        .update_while_editing(false)
        .clamp_existing_to_range(false);
    let field = match parameter.ty {
        ParameterType::F32 => field
            .speed(step.map_or(size * DRAG_RATE, |step| step * WHOLE_DRAG_RATE))
            .range(within(limits, f64::from(f32::MIN)..=f64::from(f32::MAX))),
        ParameterType::I32 => field
            .speed(whole_speed)
            .fixed_decimals(0)
            .range(within(limits, f64::from(i32::MIN)..=f64::from(i32::MAX))),
        ParameterType::U32 | ParameterType::Bool => field
            .speed(whole_speed)
            .fixed_decimals(0)
            .range(within(limits, 0.0..=f64::from(u32::MAX))),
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
    let value = match step {
        Some(step) if response.dragged() => (value / step).round() * step,
        // Typed text only counts once the field is left, so this was an arrow key.
        Some(step) if response.has_focus() => before + (value - before).signum() * step,
        _ => value,
    };
    let value = match parameter.ty {
        ParameterType::F32 => value,
        ParameterType::I32 | ParameterType::U32 | ParameterType::Bool => value.round(),
    };
    // An arrow key can go past the field's range.
    let value = limits.nearest(value);
    (
        (response.changed() && Some(value) != shown).then_some(value),
        response.dragged(),
    )
}

/// The part of `range` that is within `limits`.
fn within(limits: Limits, range: RangeInclusive<f64>) -> RangeInclusive<f64> {
    let least = limits.min.unwrap_or(f64::MIN).max(*range.start());
    let most = limits.max.unwrap_or(f64::MAX).min(*range.end());
    least..=most
}

/// The size to assume for `value`, a length being in model units, so that a drag changes it by a fraction of that size. If the
/// value is zero, or almost zero compared to a model that is `longest` along its longest side,
/// it does not say how large it should be. The size is then a tenth of the model, or 1 if that
/// is less, because not all values are lengths.
fn drag_size(value: f64, longest: f32) -> f64 {
    let usual = (f64::from(longest) / 10.0).min(1.0);
    let value = value.abs();
    if value < usual / 100.0 { usual } else { value }
}

/// A list of the choices of `parameter`, whose value is the position in that list. Returns the
/// choice that the user picked, if it is a different one.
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
            limits: Limits::default(),
            unit: None,
            about: None,
        }
    }

    /// A drag from the same length moves it by as much in reality, whatever its unit is.
    #[test]
    fn a_drag_goes_as_far_in_every_unit() {
        let model_unit = ModelUnit::new(0.01, LengthUnit::Metres).ok();
        let moved = |unit: ValueUnit, from: f64| {
            let to_model = unit.in_other(ValueUnit::MODEL, model_unit);
            let wall = Parameter {
                unit: Some(unit),
                ..parameter("wall", ParameterType::F32, Some(from / to_model))
            };
            let start = FIELD - egui::vec2(UNIT_WIDTH + 8.0, 0.0);
            let given = drag_on(wall, start, start + egui::vec2(50.0, 0.0), model_unit);
            given.last().expect("the drag gives values") * to_model - from
        };
        for from in [0.2, 0.0] {
            let usual = moved(ValueUnit::MODEL, from);
            assert!(usual > 0.0);
            for unit in ValueUnit::all() {
                let moved = moved(unit, from);
                assert!(
                    (moved / usual - 1.0).abs() < 0.2,
                    "{unit:?}: {moved}, {usual}"
                );
            }
        }
    }

    /// The values that `parameter` gets from a drag: pressing at `from`, moving to `to` over a
    /// few frames, and releasing. Each value is applied before the next frame.
    fn drag(parameter: Parameter, from: egui::Pos2, to: egui::Pos2) -> Vec<f64> {
        drag_on(parameter, from, to, None)
    }

    /// The same as [`drag`], on a model whose units are `model_unit` long.
    fn drag_on(
        parameter: Parameter,
        from: egui::Pos2,
        to: egui::Pos2,
        model_unit: Option<ModelUnit>,
    ) -> Vec<f64> {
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
        given(parameter, model_unit, frames)
    }

    /// The values that `parameter` gets from clicking its field and pressing `key` a few times.
    fn press(parameter: Parameter, key: egui::Key) -> Vec<f64> {
        let button = |pressed| egui::Event::PointerButton {
            pos: FIELD,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: default(),
        };
        let key = egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: default(),
        };
        let mut frames = vec![
            vec![],
            vec![egui::Event::PointerMoved(FIELD)],
            vec![button(true)],
            vec![button(false)],
            vec![],
        ];
        frames.extend([vec![key.clone()], vec![key.clone()], vec![key]]);
        given(parameter, None, frames)
    }

    /// The values that `parameter` gets from `frames` of events. Each value is applied before
    /// the next frame.
    fn given(
        mut parameter: Parameter,
        model_unit: Option<ModelUnit>,
        frames: Vec<Vec<egui::Event>>,
    ) -> Vec<f64> {
        let ctx = egui::Context::default();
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
                let edited = values(ui, Owner::Step(2), 0, parameters, 2.0, model_unit);
                command = command.take().or(edited.command);
            });
            // Nothing draws the frame, so its font textures are never uploaded.
            output.textures_delta.clear();
            if let Some(Command::SetValue { values }) = command {
                let [
                    NewValue {
                        step: Some(2),
                        value: Some(value),
                        ..
                    },
                ] = values[..]
                else {
                    panic!("{values:?}");
                };
                parameter.default = Some(value);
                given.push(value);
            }
        }
        given
    }

    /// The position of the field in the first row.
    const FIELD: egui::Pos2 = egui::pos2(205.0, 10.0);

    #[test]
    fn a_drag_stops_at_the_limits_and_goes_by_the_nudge() {
        let limited = |from, limits| Parameter {
            limits,
            ..parameter("amount", ParameterType::F32, Some(from))
        };
        let limits = Limits {
            min: Some(0.0),
            max: Some(1.0),
            nudge: None,
        };
        let right = FIELD + egui::vec2(400.0, 0.0);
        let given = drag(limited(0.5, limits), FIELD, right);
        assert_eq!(given.last(), Some(&1.0), "{given:?}");
        let left = FIELD - egui::vec2(400.0, 0.0);
        let given = drag(limited(0.5, limits), FIELD, left);
        assert_eq!(given.last(), Some(&0.0), "{given:?}");

        let by_quarters = Limits {
            nudge: Some(0.25),
            ..Limits::default()
        };
        let given = drag(limited(0.5, by_quarters), FIELD, right);
        assert!(given.len() > 1, "{given:?}");
        assert!(given.iter().all(|value| value % 0.25 == 0.0), "{given:?}");
    }

    #[test]
    fn whole_numbers_go_by_their_nudge() {
        let count = Parameter {
            limits: Limits {
                min: Some(4.0),
                max: None,
                nudge: Some(4.0),
            },
            ..parameter("count", ParameterType::U32, Some(8.0))
        };
        let given = drag(count.clone(), FIELD, FIELD + egui::vec2(60.0, 0.0));
        assert!(given.len() > 1, "{given:?}");
        assert!(given.iter().all(|value| value % 4.0 == 0.0), "{given:?}");
        assert_eq!(press(count, egui::Key::ArrowUp), [12.0, 16.0, 20.0]);
    }

    #[test]
    fn arrow_keys_go_by_steps_and_stop_at_the_limits() {
        let sides = Parameter {
            limits: Limits {
                min: Some(3.0),
                ..Limits::default()
            },
            ..parameter("sides", ParameterType::U32, Some(5.0))
        };
        assert_eq!(press(sides, egui::Key::ArrowDown), [4.0, 3.0]);
        let gap = Parameter {
            limits: Limits {
                min: Some(0.0),
                max: Some(1.0),
                nudge: Some(0.25),
            },
            ..parameter("gap", ParameterType::F32, Some(0.5))
        };
        assert_eq!(press(gap, egui::Key::ArrowUp), [0.75, 1.0]);
        let blend = Parameter {
            limits: Limits {
                min: Some(0.0),
                ..Limits::default()
            },
            ..parameter("blend", ParameterType::F32, Some(0.0))
        };
        assert_eq!(press(blend, egui::Key::ArrowDown), Vec::<f64>::new());
    }

    /// The script may contain any value, so only looking at it must not change anything.
    #[test]
    fn a_value_past_its_limits_is_left_until_it_is_dragged() {
        let past = Parameter {
            limits: Limits {
                max: Some(1.0),
                ..Limits::default()
            },
            ..parameter("amount", ParameterType::F32, Some(5.0))
        };
        assert_eq!(drag(past, FIELD, FIELD), Vec::<f64>::new());
    }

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
