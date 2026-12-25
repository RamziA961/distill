//! What changed between two lists of steps, in a few words for the history.

use std::collections::{BTreeMap, BTreeSet};

use super::{KindFile, ScriptFile, StepFile};

/// What a run of changes taken as one is to: a step's name, a value or its script. The
/// name field renames the step as each letter is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Merge {
    Name(usize),
    Value(usize, String),
    Script(usize),
}

/// A change in a few words, and what later changes it takes in.
type Described = (String, Option<Merge>);

/// `before`'s change to `after`.
pub(super) fn describe(before: &[StepFile], after: &[StepFile]) -> Described {
    added(before, after)
        .or_else(|| removed(before, after))
        .or_else(|| changed(before, after))
        .or_else(|| moved(before, after))
        .unwrap_or_else(|| ("Changed the steps".into(), None))
}

/// A step added at the end.
fn added(before: &[StepFile], after: &[StepFile]) -> Option<Described> {
    let (_, earlier) = after.split_last()?;
    (earlier == before).then(|| (format!("Added {}", name(after, before.len())), None))
}

/// A step removed.
fn removed(before: &[StepFile], after: &[StepFile]) -> Option<Described> {
    if before.len() != after.len() + 1 {
        return None;
    }
    let index = (0..before.len()).find(|&index| without(before, index).0 == after)?;
    Some((format!("Removed {}", name(before, index)), None))
}

/// One step changed in place.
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
    // Whether `old` with only one of its fields as in `new` is `new`.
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
        } else if let (Some(old_script), Some(new_script)) = (old.script(), new.script())
            && only(StepFile {
                kind: new.kind.clone(),
                ..old_but()
            })
            && let Some(described) = script_changed(index, &step, old_script, new_script)
        {
            described
        } else {
            (format!("Changed {step}"), None)
        },
    )
}

/// A change from `old` to `new` of the script of `step`, at `index`: its text, or one value.
fn script_changed(
    index: usize,
    step: &str,
    old: &ScriptFile,
    new: &ScriptFile,
) -> Option<Described> {
    if old.values == new.values {
        let edited = format!("Edited {step}'s script");
        return Some((edited, Some(Merge::Script(index))));
    }
    let [key] = changed_keys(&old.values, &new.values)[..] else {
        return None;
    };
    if old.text != new.text {
        return None;
    }
    let set = match new.values.get(key) {
        Some(value) => format!("Set {key} on {step} to {value}"),
        None => format!("Reset {key} on {step}"),
    };
    Some((set, Some(Merge::Value(index, key.clone()))))
}

/// A step moved, the ones between shifting along.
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

/// What to call the step at `index`: its name, or without one its operation or its place.
fn name(steps: &[StepFile], index: usize) -> String {
    let step = &steps[index];
    match (step.name.as_deref().map(str::trim), &step.kind) {
        (Some(name), _) if !name.is_empty() => name.to_string(),
        (_, KindFile::BuiltIn(operation)) => operation.name().to_string(),
        (_, KindFile::Script(_)) => format!("step {}", index + 1),
    }
}

/// `steps` without the one at `index`, and that one.
fn without(steps: &[StepFile], index: usize) -> (Vec<StepFile>, StepFile) {
    let mut steps = steps.to_vec();
    let step = steps.remove(index);
    (steps, step)
}

/// The keys whose values differ between `old` and `new`, in either.
fn changed_keys<'a>(
    old: &'a BTreeMap<String, f64>,
    new: &'a BTreeMap<String, f64>,
) -> Vec<&'a String> {
    let keys: BTreeSet<&String> = old
        .keys()
        .chain(new.keys())
        .filter(|key| old.get(*key) != new.get(*key))
        .collect();
    keys.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use distill_bevy::Operation;

    use super::*;

    fn step(name: &str, script: &str) -> StepFile {
        StepFile::of_script(Some(name), script)
    }

    fn steps() -> Vec<StepFile> {
        vec![step("grow", "a"), step("ripple", "b"), step("hollow", "c")]
    }

    fn change(before: &[StepFile], after: &[StepFile]) -> String {
        describe(before, after).0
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
            kind: KindFile::BuiltIn(Operation::TrueDistances),
        });
        assert_eq!(change(&before, &built_in), "Added true distances");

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
        edited[0].script_mut().text = "a2".into();
        assert_eq!(change(&before, &edited), "Edited grow's script");

        let mut set = before.clone();
        set[0].script_mut().values.insert("amount".into(), 0.25);
        assert_eq!(change(&before, &set), "Set amount on grow to 0.25");
        assert_eq!(change(&set, &before), "Reset amount on grow");
    }
}
