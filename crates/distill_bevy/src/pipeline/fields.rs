//! Decides which field each step of a run reads and writes, and which field the preview shows.
//! The steps write the result and one scratch field in turn, so a run writes two or three
//! fields, however many steps it has.

use crate::sdf::FieldHandle;

/// A field that a run reads or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    /// The voxelized mesh, from which every run starts.
    Mesh,
    /// The pipeline's result, written by the last step that runs.
    Result,
    /// A field that the steps in between write, taking turns with the result.
    Scratch,
    /// The output of the step that the preview shows, if that is not the result.
    Preview,
}

/// What the preview shows: the result, the voxelized mesh if no step runs before that point, or
/// the output of step `0`, which runs and is kept in a field of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    Result,
    Mesh,
    Step(usize),
}

/// What the preview shows if it asks for step `preview`, given which steps run. This is the
/// output of the last step that runs, up to and including that one.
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

/// The steps that run, in order, each with the field that it reads and the field that it writes.
///
/// The first step reads the voxelized mesh. The output of step `preview` goes into
/// [`Field::Preview`], and that of the last step into [`Field::Result`]. The steps in between
/// write the result and [`Field::Scratch`] in turn, so that no step writes the field that it
/// reads.
pub(super) fn schedule(running: &[bool], preview: Option<usize>) -> Vec<(usize, Field, Field)> {
    let steps: Vec<usize> = (0..running.len()).filter(|&step| running[step]).collect();
    // Go backwards from the last step. Each step writes a field that the step after it does not
    // write.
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

/// The fields that a run reads and writes, by their purpose.
pub(super) struct RunFields {
    mesh: FieldHandle,
    result: FieldHandle,
    /// Only there if a step writes it.
    pub(super) scratch: Option<FieldHandle>,
    /// Only there if a step is previewed.
    preview: Option<FieldHandle>,
}

impl RunFields {
    /// The fields that `schedule` writes, for a run that starts from `mesh`. They are taken from
    /// `spare`, or made if there are none left.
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
        // Steps that pass their input through do not have a pass.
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
        // The last step that runs writes the result.
        assert_eq!(shown(&running, Some(3)), Shown::Result);
        // There is no such step.
        assert_eq!(shown(&running, Some(9)), Shown::Result);
    }
}
