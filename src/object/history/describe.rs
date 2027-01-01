//! Describes the difference between two states of the steps and modules in a few words, for the
//! history.

use std::collections::BTreeSet;

use distill_core::object::{KindFile, PipelineFile, StepFile};

/// What is being changed in a run of changes that counts as one: the name of a step, a value, or
/// the text of its script. A module has values and a text of its own. The name field renames the
/// step with every letter that is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Merge {
    Name(usize),
    Value(usize, String),
    Script(usize),
    ModuleValue(String, String),
    Module(String),
}

/// A change in a few words, and which later changes are merged into it.
type Described = (String, Option<Merge>);

/// Describes the change from `before` to `after`.
pub(super) fn describe(before: &PipelineFile, after: &PipelineFile) -> Described {
    if before.modules == after.modules {
        return steps_changed(&before.steps, &after.steps);
    }
    if let Some((from, to)) = renamed_module(before, after) {
        return (format!("Renamed module {from} to {to}"), None);
    }
    let changed = changed_modules(before, after);
    if before.steps != after.steps {
        let of_steps = values_in_steps(&before.steps, &after.steps);
        let of_modules = values_in_modules(&changed);
        return match (of_steps, of_modules) {
            (Some((of_steps, _)), Some(of_modules)) => {
                let count = of_steps.len() + of_modules.len();
                (format!("Set {count} values"), None)
            }
            _ => ("Changed the steps and modules".into(), None),
        };
    }
    match changed[..] {
        [(name, None, _)] => (format!("Added module {name}"), None),
        [(name, _, None)] => (format!("Removed module {name}"), None),
        [(name, Some(old), Some(new))] => text_changed(name, old, new),
        _ => match values_in_modules(&changed) {
            Some(values) => (format!("Set {} values", values.len()), None),
            None => ("Changed the modules".into(), None),
        },
    }
}

/// The old and the new name of the module that was renamed between `before` and `after`, if one was.
/// Nothing else takes one module away and adds another in a single change.
pub(super) fn renamed_module<'a>(
    before: &'a PipelineFile,
    after: &'a PipelineFile,
) -> Option<(&'a str, &'a str)> {
    let only_in = |file: &'a PipelineFile, other: &PipelineFile| {
        let mut names = (file.modules.keys()).filter(|name| !other.modules.contains_key(*name));
        let name = names.next()?;
        names.next().is_none().then_some(name.as_str())
    };
    Some((only_in(before, after)?, only_in(after, before)?))
}

/// The modules that differ between `before` and `after`: each one's name, and its text in both if it
/// has one there.
fn changed_modules<'a>(
    before: &'a PipelineFile,
    after: &'a PipelineFile,
) -> Vec<(&'a str, Option<&'a str>, Option<&'a str>)> {
    let names: BTreeSet<_> = before.modules.keys().chain(after.modules.keys()).collect();
    let text = |file: &'a PipelineFile, name| file.modules.get(name).map(String::as_str);
    (names.into_iter())
        .map(|name| (name.as_str(), text(before, name), text(after, name)))
        .filter(|(_, old, new)| old != new)
        .collect()
}

/// The names of the values that differ in `changed` modules, if nothing else differs.
fn values_in_modules(changed: &[(&str, Option<&str>, Option<&str>)]) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for (_, old, new) in changed {
        let values = distill_script::changed_values((*old)?, (*new)?)?;
        names.extend(values.into_iter().map(|(name, _)| name));
    }
    Some(names)
}

/// Describes a change of the text of the module `name` from `old` to `new`.
fn text_changed(name: &str, old: &str, new: &str) -> Described {
    match distill_script::changed_values(old, new).as_deref() {
        Some([(value, to)]) => (
            format!("Set {value} in module {name} to {to}"),
            Some(Merge::ModuleValue(name.to_string(), value.clone())),
        ),
        Some(values @ [_, ..]) => (
            format!("Set {} values in module {name}", values.len()),
            None,
        ),
        Some([]) | None => (
            format!("Edited module {name}"),
            Some(Merge::Module(name.to_string())),
        ),
    }
}

/// Describes a change of the steps alone.
fn steps_changed(before: &[StepFile], after: &[StepFile]) -> Described {
    added(before, after)
        .or_else(|| removed(before, after))
        .or_else(|| changed(before, after))
        .or_else(|| moved(before, after))
        .or_else(|| values_set(before, after))
        .unwrap_or_else(|| ("Changed the steps".into(), None))
}

/// A step was added at the end.
fn added(before: &[StepFile], after: &[StepFile]) -> Option<Described> {
    let (_, earlier) = after.split_last()?;
    (earlier == before).then(|| (format!("Added {}", name(after, before.len())), None))
}

/// A step was removed.
fn removed(before: &[StepFile], after: &[StepFile]) -> Option<Described> {
    if before.len() != after.len() + 1 {
        return None;
    }
    let index = (0..before.len()).find(|&index| without(before, index).0 == after)?;
    Some((format!("Removed {}", name(before, index)), None))
}

/// One step was changed in place.
fn changed(before: &[StepFile], after: &[StepFile]) -> Option<Described> {
    if before.len() != after.len() {
        return None;
    }
    let mut differ = (0..before.len()).filter(|&index| before[index] != after[index]);
    let (index, None) = (differ.next()?, differ.next()) else {
        return None;
    };
    let (old, new) = (&before[index], &after[index]);
    let step = name(before, index);
    // Whether `old` becomes `new` when a single one of its fields is replaced.
    let only = |same: StepFile| same == *new;
    let old_but = || old.clone();
    Some(
        if only(StepFile {
            name: new.name.clone(),
            ..old_but()
        }) {
            let renamed = format!("Renamed {step} to {}", name(after, index));
            (renamed, Some(Merge::Name(index)))
        } else if only(StepFile {
            enabled: new.enabled,
            ..old_but()
        }) {
            let state = if new.enabled { "on" } else { "off" };
            (format!("Switched {step} {state}"), None)
        } else if only(StepFile {
            kind: new.kind.clone(),
            ..old_but()
        }) {
            kind_changed(index, &step, &old.kind, &new.kind)
        } else {
            (format!("Changed {step}"), None)
        },
    )
}

/// Describes a change from `old` to `new` in what `step`, at `index`, runs. This is either its
/// values or its script.
fn kind_changed(index: usize, step: &str, old: &KindFile, new: &KindFile) -> Described {
    match changed_values(old, new).as_deref() {
        Some([(name, value)]) => (
            format!("Set {name} on {step} to {value}"),
            Some(Merge::Value(index, name.clone())),
        ),
        Some(values @ [_, ..]) => (format!("Set {} values on {step}", values.len()), None),
        Some([]) | None => match new {
            KindFile::Script(_) => (
                format!("Edited {step}'s script"),
                Some(Merge::Script(index)),
            ),
            KindFile::BuiltIn(_) => (format!("Changed {step}"), None),
        },
    }
}

/// The values that differ between `old` and `new`, as they are in `new`, if nothing else
/// differs.
fn changed_values(old: &KindFile, new: &KindFile) -> Option<Vec<(String, f64)>> {
    match (old, new) {
        (KindFile::Script(old), KindFile::Script(new)) => {
            distill_script::changed_values(&old.text, &new.text)
        }
        (KindFile::BuiltIn(old), KindFile::BuiltIn(new)) if old.operation() == new.operation() => {
            let pairs = old.values().zip(new.values());
            let changed = pairs.filter(|(old, new)| old != new);
            Some(changed.map(|(_, (s, v))| (s.name.to_string(), v)).collect())
        }
        _ => None,
    }
}

/// Values were set on several steps at once.
fn values_set(before: &[StepFile], after: &[StepFile]) -> Option<Described> {
    let (names, steps) = values_in_steps(before, after)?;
    let set = match &names[..] {
        [first, rest @ ..] if rest.iter().all(|name| name == first) => {
            format!("Set {first} on {steps} steps")
        }
        _ => format!("Set {} values", names.len()),
    };
    Some((set, None))
}

/// The names of the values that differ between `before` and `after`, if nothing else differs, and on
/// how many steps.
fn values_in_steps(before: &[StepFile], after: &[StepFile]) -> Option<(Vec<String>, usize)> {
    if before.len() != after.len() {
        return None;
    }
    let mut names = Vec::new();
    let mut steps = 0;
    for (old, new) in before.iter().zip(after).filter(|(old, new)| old != new) {
        let same = StepFile {
            kind: new.kind.clone(),
            ..old.clone()
        };
        if same != *new {
            return None;
        }
        steps += 1;
        let values = changed_values(&old.kind, &new.kind)?;
        names.extend(values.into_iter().map(|(name, _)| name));
    }
    Some((names, steps))
}

/// A step was moved, and the ones in between shifted by one.
fn moved(before: &[StepFile], after: &[StepFile]) -> Option<Described> {
    if before.len() != after.len() {
        return None;
    }
    for from in 0..before.len() {
        let (rest, step) = without(before, from);
        for to in (0..before.len()).filter(|&to| to != from) {
            let mut moved = rest.clone();
            moved.insert(to, step.clone());
            if moved == after {
                let moved = format!("Moved {} to place {}", name(before, from), to + 1);
                return Some((moved, None));
            }
        }
    }
    None
}

/// What to call the step at `index`: its name, or otherwise its position.
fn name(steps: &[StepFile], index: usize) -> String {
    let label = steps[index].label().map(str::to_string);
    label.unwrap_or_else(|| format!("step {}", index + 1))
}

/// `steps` without the one at `index`, and that step itself.
fn without(steps: &[StepFile], index: usize) -> (Vec<StepFile>, StepFile) {
    let mut steps = steps.to_vec();
    let step = steps.remove(index);
    (steps, step)
}

#[cfg(test)]
mod tests {
    use distill_core::object::{BuiltIn, Operation, PERCENT};

    use super::*;

    fn step(name: &str, script: &str) -> StepFile {
        StepFile::of_script(Some(name), script)
    }

    fn steps() -> Vec<StepFile> {
        vec![step("grow", "a"), step("ripple", "b"), step("hollow", "c")]
    }

    fn change(before: &[StepFile], after: &[StepFile]) -> String {
        steps_changed(before, after).0
    }

    #[test]
    fn each_kind_of_change_is_described() {
        let before = steps();
        let mut added = before.clone();
        added.push(step("", "d"));
        assert_eq!(change(&before, &added), "Added step 4");
        assert_eq!(change(&before, &before[1..]), "Removed grow");

        let mut built_in = before.clone();
        built_in.push(StepFile {
            name: None,
            enabled: true,
            kind: KindFile::BuiltIn(BuiltIn::new(Operation::TrueDistances)),
        });
        assert_eq!(change(&before, &built_in), "Added true distances");
        let crumbs = |percent| {
            let mut crumbs = BuiltIn::new(Operation::RemoveCrumbs);
            crumbs.set(PERCENT, percent).unwrap();
            let mut steps = built_in.clone();
            steps.last_mut().unwrap().kind = KindFile::BuiltIn(crumbs);
            steps
        };
        assert_eq!(
            change(&crumbs(1.0), &crumbs(5.0)),
            "Set percent on remove crumbs to 5"
        );

        let mut moved = before.clone();
        let grow = moved.remove(0);
        moved.insert(2, grow);
        assert_eq!(change(&before, &moved), "Moved grow to place 3");

        let mut renamed = before.clone();
        renamed[1].name = Some("waves".into());
        assert_eq!(change(&before, &renamed), "Renamed ripple to waves");
        let mut off = before.clone();
        off[2].enabled = false;
        assert_eq!(change(&before, &off), "Switched hollow off");
        let mut edited = before.clone();
        edited[0].script_mut().unwrap().text = "a2".into();
        assert_eq!(change(&before, &edited), "Edited grow's script");

        let with = |a: f64, b: f64| {
            let script = format!("override a: f32 = {a:?}; override b: f32 = {b:?};");
            vec![
                step("grow", &script),
                step("ripple", &script),
                step("hollow", "c"),
            ]
        };
        let before = with(1.0, 2.0);
        let mut set = with(1.0, 2.0);
        set[0] = with(0.25, 2.0).remove(0);
        assert_eq!(change(&before, &set), "Set a on grow to 0.25");
        set[0] = with(0.25, 0.5).remove(0);
        assert_eq!(change(&before, &set), "Set 2 values on grow");
        assert_eq!(change(&before, &with(0.25, 2.0)), "Set a on 2 steps");
        // One of two steps that only differ in their values.
        let ball = |a: f64| step("ball", &format!("override a: f32 = {a:?};"));
        let moved = change(&[ball(1.0), ball(2.0)], &[ball(2.0), ball(1.0)]);
        assert_eq!(moved, "Moved ball to place 2");
        assert_eq!(change(&before, &with(0.25, 0.5)), "Set 4 values");
    }

    #[test]
    fn changes_of_modules_are_described() {
        let file = |radius: f64, modules: &[(&str, &str)]| PipelineFile {
            steps: vec![step("grow", &format!("override a: f32 = {radius:?};"))],
            modules: (modules.iter())
                .map(|(name, text)| (name.to_string(), text.to_string()))
                .collect(),
        };
        let [one, two] = ["override r: f32 = 1.0;", "override r: f32 = 2.0;"];
        let before = file(1.0, &[("hub", one), ("rim", one)]);
        for (after, change) in [
            (file(1.0, &[("hub", one)]), "Removed module rim"),
            (
                file(1.0, &[("hub", one), ("edge", one)]),
                "Renamed module rim to edge",
            ),
            // What imports it changes too.
            (
                file(2.0, &[("hub", two), ("edge", one)]),
                "Renamed module rim to edge",
            ),
            (
                file(1.0, &[("hub", two), ("rim", one)]),
                "Set r in module hub to 2",
            ),
            (
                file(1.0, &[("hub", "fn f() {}"), ("rim", one)]),
                "Edited module hub",
            ),
            (file(1.0, &[("hub", two), ("rim", two)]), "Set 2 values"),
            (file(1.0, &[("hub", two)]), "Changed the modules"),
            (file(2.0, &[("hub", two), ("rim", one)]), "Set 2 values"),
            (file(2.0, &[("hub", one)]), "Changed the steps and modules"),
        ] {
            assert_eq!(describe(&before, &after).0, change);
        }
        assert_eq!(
            describe(&file(1.0, &[]), &file(1.0, &[("hub", one)])).0,
            "Added module hub"
        );
    }
}
