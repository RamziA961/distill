//! What may be wrong with the model that is shown: that it is not what the steps now make, because
//! one is broken, or that parts are cut off, detail is lost, or there are holes. This is the only
//! place that works it out. It is shown in the corner of the 3D view, in the Export panel, and once
//! an export is saved, and the status that agents read is filled in from it.

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_bevy::{
    Coarsened, FACE_NAMES, GridRoom, Pipeline, PipelineStatus, SdfPipeline, VoxelResolution,
};

/// The components of the model's entity that say what may be wrong with it.
type Checked = (
    &'static SdfPipeline,
    Option<&'static PipelineStatus>,
    Option<&'static GridRoom>,
    Option<&'static Coarsened>,
);

/// Gives the warnings about the open object's model.
#[derive(SystemParam)]
pub struct ModelWarnings<'w, 's> {
    models: Query<'w, 's, Checked>,
    resolution: Res<'w, VoxelResolution>,
    pipelines: Res<'w, Assets<Pipeline>>,
}

impl ModelWarnings<'_, '_> {
    /// What may be wrong with the model as it is now. This is `None` while the model settles,
    /// because it is not known yet.
    pub fn now(&self) -> Option<Vec<Warning>> {
        let Some((pipeline, status, room, coarsened)) = self.models.iter().next() else {
            return Some(Vec::new());
        };
        let status = status.filter(|status| status.is_settled())?;
        let steps = self.pipelines.get(&pipeline.pipeline)?.steps.len();
        Some(Warning::of(
            room,
            coarsened,
            *self.resolution,
            Some(status),
            steps,
        ))
    }
}

/// Something that may be wrong with the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Warning {
    /// These steps, counted from 0, are broken, so the model is not what the steps now make.
    Broken {
        steps: Vec<usize>,
        /// Whether the model is from when all steps last worked, and not only what they start from.
        older: bool,
    },
    /// The model continues past these sides of the grid, and is cut off there.
    CutOff(Vec<&'static str>),
    /// Parts of the model may be completely outside these sides of the grid, and be missing.
    MayGoOn(Vec<&'static str>),
    /// The voxels are coarser than set, so that the bricks fit in memory. The resolution set
    /// took `bricks`, and `most` are allowed.
    Coarser {
        used: u32,
        set: u32,
        bricks: u32,
        most: u32,
    },
    /// The surface after these steps, counted from 0, may have holes.
    Holes(Vec<usize>),
}

impl Warning {
    /// What may be wrong with the model, according to what is known of it so far. While the model
    /// settles, this may still change.
    pub fn of(
        room: Option<&GridRoom>,
        coarsened: Option<&Coarsened>,
        VoxelResolution(set): VoxelResolution,
        status: Option<&PipelineStatus>,
        steps: usize,
    ) -> Vec<Self> {
        let cut = faces(room.map_or([false; 6], GridRoom::cut));
        let past = faces(room.map_or([false; 6], GridRoom::heads_past));
        let coarser = coarsened.filter(|coarsened| coarsened.resolution < set);
        let leaked = |&step: &usize| status.is_some_and(|status| status.leaked(step));
        let leaked: Vec<_> = (0..steps).filter(leaked).collect();
        let broken: Vec<_> = status
            .into_iter()
            .flat_map(PipelineStatus::broken)
            .collect();
        let warnings = [
            (!broken.is_empty()).then(|| Self::Broken {
                steps: broken,
                older: status.is_some_and(PipelineStatus::is_older),
            }),
            (!cut.is_empty()).then_some(Self::CutOff(cut)),
            (!past.is_empty()).then_some(Self::MayGoOn(past)),
            coarser.map(|coarsened| Self::Coarser {
                used: coarsened.resolution,
                set,
                bricks: coarsened.bricks,
                most: coarsened.most,
            }),
            (!leaked.is_empty()).then_some(Self::Holes(leaked)),
        ];
        warnings.into_iter().flatten().collect()
    }

    /// Whether this says that the surface after the step number `step`, counted from 0, may have
    /// holes.
    pub fn is_holes_after(&self, step: usize) -> bool {
        matches!(self, Self::Holes(steps) if steps.contains(&step))
    }

    /// The warning in a few words.
    pub fn text(&self) -> String {
        match self {
            Self::Broken { steps, older } => {
                let shown = match older {
                    true => "Showing the last working model",
                    false => "No result yet",
                };
                let has = if steps.len() == 1 { "has" } else { "have" };
                format!("{shown}: {} {has} an error", numbered(steps))
            }
            Self::CutOff(sides) => format!("Cut off {}", at(sides)),
            Self::MayGoOn(sides) => match sides.len() {
                6 => "Parts may be missing on any side".to_string(),
                _ => format!("Parts may be missing past {}", sides.join(", ")),
            },
            Self::Coarser { used, set, .. } => format!("Less detail: {used} of {set}"),
            Self::Holes(steps) => {
                format!("There may be holes after {}", numbered(steps))
            }
        }
    }

    /// What the warning means, and what to do about it.
    pub fn hint(&self) -> &'static str {
        match self {
            Self::Broken { .. } => {
                "Other changes do not show either until the step is fixed, switched off or removed. \
                 The model cannot be exported until then."
            }
            Self::CutOff(_) => {
                "The model goes on past the most room it can have there. That is as it should be \
                 for a shape with no end, such as a ground plane; otherwise, cut the shape to \
                 size in a step."
            }
            Self::MayGoOn(_) => {
                "Something seems to lie just outside the space that distill works in, so it is \
                 not in the picture or in exports. Check that everything you added is there, and \
                 move what is missing closer to the model."
            }
            Self::Coarser { .. } => {
                "The model takes more memory than it may at the detail set, so it is worked out \
                 coarser. A smaller surface, or fewer deep offsets, brings the detail back."
            }
            Self::Holes(_) => {
                "The surface is finer than the grid can follow there. Make thin parts thicker, or \
                 the script smoother."
            }
        }
    }
}

/// `steps`, which are counted from 0, in words and as people count them, such as "steps 1, 3".
fn numbered(steps: &[usize]) -> String {
    let word = if steps.len() == 1 { "step" } else { "steps" };
    let steps: Vec<_> = steps.iter().map(|step| (step + 1).to_string()).collect();
    format!("{word} {}", steps.join(", "))
}

/// Where `sides` are, in words.
fn at(sides: &[&str]) -> String {
    match sides.len() {
        6 => "on every side".to_string(),
        _ => format!("at {}", sides.join(", ")),
    }
}

/// The names of the grid's `faces` that are set.
fn faces(faces: [bool; 6]) -> Vec<&'static str> {
    let named = FACE_NAMES.into_iter().zip(faces);
    named
        .filter_map(|(name, set)| set.then_some(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_with_nothing_wrong_has_no_warnings() {
        let (set, status) = (VoxelResolution(512), PipelineStatus::default());
        let of = |coarsened: Option<Coarsened>| {
            Warning::of(
                Some(&GridRoom::default()),
                coarsened.as_ref(),
                set,
                Some(&status),
                3,
            )
        };
        assert_eq!(of(None), []);
        let coarsened = |resolution| Coarsened {
            resolution,
            bricks: 2,
            most: 1,
        };
        assert_eq!(of(Some(coarsened(512))), [], "as fine as set");
        let coarser = Warning::Coarser {
            used: 436,
            set: 512,
            bricks: 2,
            most: 1,
        };
        assert_eq!(of(Some(coarsened(436))), [coarser]);
    }

    #[test]
    fn warnings_name_the_sides_and_count_steps_from_one() {
        let sides = faces([false, true, false, false, true, false]);
        assert_eq!(Warning::CutOff(sides).text(), "Cut off at +x, -z");
        let all = Warning::CutOff(faces([true; 6]));
        assert_eq!(all.text(), "Cut off on every side");
        let holes = Warning::Holes(vec![0, 2]);
        assert_eq!(holes.text(), "There may be holes after steps 1, 3");
        let broken = |steps, older| Warning::Broken { steps, older }.text();
        assert_eq!(
            broken(vec![1], true),
            "Showing the last working model: step 2 has an error"
        );
        assert_eq!(
            broken(vec![0, 1], false),
            "No result yet: steps 1, 2 have an error"
        );
    }
}
