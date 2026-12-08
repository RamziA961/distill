//! Changes to the pipeline's list of steps, keeping the selected and previewed steps on the
//! same steps as they move.

use distill_bevy::PipelineStep;

/// One change to the list of steps.
#[derive(Debug)]
pub(super) enum StepEdit {
    /// Adds a step at the end and selects it.
    Add(PipelineStep),
    Remove(usize),
    /// Moves a step up (`-1`) or down (`1`) the list.
    Move(usize, isize),
    Toggle(usize),
    Rename(usize, String),
}

/// The steps, which is open in the editor and which is previewed, if any.
pub(super) struct StepList<'a> {
    pub steps: &'a mut Vec<PipelineStep>,
    pub selected: &'a mut usize,
    pub preview: &'a mut Option<usize>,
}

impl StepList<'_> {
    pub fn apply(&mut self, edit: StepEdit) {
        match edit {
            StepEdit::Add(step) => {
                self.steps.push(step);
                *self.selected = self.steps.len() - 1;
            }
            StepEdit::Remove(index) => {
                if index >= self.steps.len() {
                    return;
                }
                self.steps.remove(index);
                // The selected step stays open; if it was removed, the one after it opens.
                if *self.selected > index {
                    *self.selected -= 1;
                }
                *self.selected = (*self.selected).min(self.steps.len().saturating_sub(1));
                *self.preview = match *self.preview {
                    Some(preview) if preview == index => None,
                    Some(preview) if preview > index => Some(preview - 1),
                    preview => preview,
                };
            }
            StepEdit::Move(index, by) => {
                let Some(to) = index
                    .checked_add_signed(by)
                    .filter(|to| *to < self.steps.len() && index < self.steps.len())
                else {
                    return;
                };
                self.steps.swap(index, to);
                let follow = |at: &mut usize| {
                    if *at == index {
                        *at = to;
                    } else if *at == to {
                        *at = index;
                    }
                };
                follow(self.selected);
                if let Some(preview) = self.preview.as_mut() {
                    follow(preview);
                }
            }
            StepEdit::Toggle(index) => {
                if let Some(step) = self.steps.get_mut(index) {
                    step.enabled = !step.enabled;
                }
            }
            StepEdit::Rename(index, name) => {
                if let Some(step) = self.steps.get_mut(index) {
                    step.name = Some(name);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::asset::{AssetId, Handle, uuid::Uuid};
    use distill_bevy::ScriptSource;

    use super::*;

    /// A step told apart by `n`.
    fn step(n: u128) -> PipelineStep {
        PipelineStep::new(Handle::Uuid(Uuid::from_u128(n), Default::default()))
    }

    fn ids(steps: &[PipelineStep]) -> Vec<AssetId<ScriptSource>> {
        steps.iter().map(|step| step.script.id()).collect()
    }

    /// Applies `edit` to steps 1 to 4, with step `selected` open and `preview` previewed,
    /// giving the steps, the selected and the previewed step.
    fn edited(
        edit: StepEdit,
        mut selected: usize,
        mut preview: Option<usize>,
    ) -> (Vec<PipelineStep>, usize, Option<usize>) {
        let mut steps = (1..=4).map(step).collect();
        StepList {
            steps: &mut steps,
            selected: &mut selected,
            preview: &mut preview,
        }
        .apply(edit);
        (steps, selected, preview)
    }

    fn order(numbers: &[u128]) -> Vec<AssetId<ScriptSource>> {
        ids(&numbers.iter().copied().map(step).collect::<Vec<_>>())
    }

    #[test]
    fn an_added_step_goes_last_and_is_selected() {
        let (steps, selected, _) = edited(StepEdit::Add(step(5)), 0, None);
        assert_eq!(ids(&steps), order(&[1, 2, 3, 4, 5]));
        assert_eq!(selected, 4);
    }

    #[test]
    fn removing_a_step_keeps_the_selected_and_previewed_steps() {
        let (steps, selected, preview) = edited(StepEdit::Remove(1), 3, Some(2));
        assert_eq!(ids(&steps), order(&[1, 3, 4]));
        assert_eq!((selected, preview), (2, Some(1)));
    }

    #[test]
    fn removing_the_selected_step_opens_the_one_after_it() {
        let (_, selected, _) = edited(StepEdit::Remove(1), 1, None);
        assert_eq!(selected, 1);
        let (_, selected, _) = edited(StepEdit::Remove(3), 3, None);
        assert_eq!(selected, 2, "or the one before, if it was last");
    }

    #[test]
    fn removing_the_previewed_step_stops_previewing() {
        let (_, _, preview) = edited(StepEdit::Remove(2), 0, Some(2));
        assert_eq!(preview, None);
    }

    #[test]
    fn a_moved_step_keeps_its_selection_and_preview() {
        let (steps, selected, preview) = edited(StepEdit::Move(1, 1), 1, Some(2));
        assert_eq!(ids(&steps), order(&[1, 3, 2, 4]));
        assert_eq!((selected, preview), (2, Some(1)));
    }

    #[test]
    fn moving_past_either_end_changes_nothing() {
        let (steps, ..) = edited(StepEdit::Move(0, -1), 0, None);
        assert_eq!(ids(&steps), order(&[1, 2, 3, 4]));
        let (steps, ..) = edited(StepEdit::Move(3, 1), 0, None);
        assert_eq!(ids(&steps), order(&[1, 2, 3, 4]));
    }

    #[test]
    fn toggling_switches_a_step_off_and_on() {
        let (steps, ..) = edited(StepEdit::Toggle(2), 0, None);
        assert!(!steps[2].enabled);
        assert!(steps[1].enabled);
    }

    #[test]
    fn renaming_names_the_step() {
        let (steps, ..) = edited(StepEdit::Rename(1, "twist".into()), 0, None);
        assert_eq!(steps[1].name.as_deref(), Some("twist"));
    }
}
