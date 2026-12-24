//! Which field each step of a run reads and writes, and which the preview shows. A run
//! writes the result and one scratch field in turn, so it writes two or three fields
//! however many steps it has.

use crate::sdf::FieldHandle;

/// A field a run reads or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    /// The voxelized mesh, which every run starts from.
    Mesh,
    /// The pipeline's result, which the last step that runs writes.
    Result,
    /// What steps between write, in turn with the result.
    Scratch,
    /// The output of the step the preview shows, when that is not the result.
    Preview,
}

/// What the preview shows: the result, the voxelized mesh before any step that runs, or
/// the output of step `0`, which runs, kept in a field of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    Result,
    Mesh,
    Step(usize),
}

/// What the preview shows of `preview`, the step it asks for, given which steps run: the
/// output of the last step up to it that runs.
pub(super) fn shown(running: &[bool], preview: Option<usize>) -> Shown {
    let Some(preview) = preview.filter(|&step| step < running.len()) else {
        return Shown::Result;
    };
    let last = |end: usize| (0..end).rev().find(|&step| running[step]);
    match last(preview + 1) {
        None => Shown::Mesh,
        Some(step) if Some(step) == last(running.len()) => Shown::Result,
        Some(step) => Shown::Step(step),
    }
}

/// Each step that runs, in order, with the field it reads and the field it writes: from
/// the voxelized mesh, `preview`'s output into [`Field::Preview`], the last into
/// [`Field::Result`], and the steps between into the result and [`Field::Scratch`] in
/// turn, so that none writes the field it reads.
pub(super) fn schedule(running: &[bool], preview: Option<usize>) -> Vec<(usize, Field, Field)> {
    let steps: Vec<usize> = (0..running.len()).filter(|&step| running[step]).collect();
    // From the last back: each writes what the one after does not read from it.
    let mut outputs = vec![Field::Result; steps.len()];
    for index in (0..steps.len().saturating_sub(1)).rev() {
        outputs[index] = if Some(steps[index]) == preview {
            Field::Preview
        } else if outputs[index + 1] == Field::Result {
            Field::Scratch
        } else {
            Field::Result
        };
    }
    let inputs = std::iter::once(Field::Mesh).chain(outputs.iter().copied());
    steps
        .into_iter()
        .zip(inputs)
        .zip(outputs.iter().copied())
        .map(|((step, input), output)| (step, input, output))
        .collect()
}

/// The fields a run reads and writes, by what each is to it.
pub(super) struct RunFields {
    mesh: FieldHandle,
    result: FieldHandle,
    /// Only for steps that write it.
    pub(super) scratch: Option<FieldHandle>,
    /// Only for a step previewed.
    preview: Option<FieldHandle>,
}

impl RunFields {
    /// Those `schedule` writes, starting from `mesh`: from `spare`, or new ones.
    pub(super) fn take(
        schedule: &[(usize, Field, Field)],
        mesh: FieldHandle,
        spare: &mut Vec<FieldHandle>,
    ) -> Self {
        let mut take = || spare.pop().unwrap_or_else(FieldHandle::new);
        let writes = |field| schedule.iter().any(|&(_, _, output)| output == field);
        Self {
            mesh,
            result: take(),
            scratch: writes(Field::Scratch).then(&mut take),
            preview: writes(Field::Preview).then(&mut take),
        }
    }

    pub(super) fn get(&self, field: Field) -> &FieldHandle {
        let taken = "taken for the steps that write it";
        match field {
            Field::Mesh => &self.mesh,
            Field::Result => &self.result,
            Field::Scratch => self.scratch.as_ref().expect(taken),
            Field::Preview => self.preview.as_ref().expect(taken),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use Field::{Mesh, Preview, Result, Scratch};

    #[test]
    fn steps_write_the_result_and_scratch_in_turn_ending_in_the_result() {
        assert_eq!(schedule(&[], None), []);
        assert_eq!(schedule(&[true], None), [(0, Mesh, Result)]);
        assert_eq!(
            schedule(&[true; 3], None),
            [
                (0, Mesh, Result),
                (1, Result, Scratch),
                (2, Scratch, Result)
            ]
        );
        // Steps that pass their input through have no pass.
        assert_eq!(
            schedule(&[true, false, true, false], None),
            [(0, Mesh, Scratch), (2, Scratch, Result)]
        );
    }

    #[test]
    fn the_previewed_step_writes_its_own_field() {
        assert_eq!(
            schedule(&[true; 4], Some(1)),
            [
                (0, Mesh, Result),
                (1, Result, Preview),
                (2, Preview, Scratch),
                (3, Scratch, Result),
            ]
        );
        assert_eq!(
            schedule(&[true; 2], Some(0)),
            [(0, Mesh, Preview), (1, Preview, Result)]
        );
    }

    #[test]
    fn the_preview_shows_the_last_step_up_to_it_that_runs() {
        let running = [false, true, false, true];
        assert_eq!(shown(&running, None), Shown::Result);
        assert_eq!(shown(&running, Some(0)), Shown::Mesh);
        assert_eq!(shown(&running, Some(2)), Shown::Step(1));
        // The last step that runs is the result's.
        assert_eq!(shown(&running, Some(3)), Shown::Result);
        // A step there is not.
        assert_eq!(shown(&running, Some(9)), Shown::Result);
    }
}
