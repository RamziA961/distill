//! `distill/view`: how the preview draws the result, and the section through it.

use bevy::prelude::*;
use bevy_remote::BrpResult;
use distill_bevy::{PreviewView, SectionAxis, SectionView, ThinWalls};
use distill_protocol::{Axis, PreviewMode, SectionParams, SectionState, ViewParams, ViewState};
use serde_json::Value;

use super::{answer, invalid, parse};

pub(super) fn view(
    In(params): In<Option<Value>>,
    mut mode: ResMut<PreviewView>,
    mut section: ResMut<SectionView>,
    mut thin: ResMut<ThinWalls>,
) -> BrpResult {
    let ViewParams {
        mode: new_mode,
        section: new_section,
        thin_wall,
    } = parse(params)?;
    // Check everything before changing anything, so that a call that fails has no effect.
    if thin_wall.is_some_and(|threshold| !(threshold.is_finite() && threshold > 0.0)) {
        return Err(invalid(
            "A thin wall's thickness is more than zero, in model units.".into(),
        ));
    }
    let new_section = match new_section {
        Some(params) => changed(*section, params)?,
        None => *section,
    };

    if thin_wall.is_some() && thin.threshold != thin_wall {
        thin.threshold = thin_wall;
    }
    if let Some(new_mode) = new_mode {
        mode.set_if_neq(shown(new_mode));
    }
    section.set_if_neq(new_section);
    answer(ViewState {
        mode: named(*mode),
        section: SectionState {
            enabled: section.enabled,
            axis: section.axis().map(|axis| match axis {
                SectionAxis::X => Axis::X,
                SectionAxis::Y => Axis::Y,
                SectionAxis::Z => Axis::Z,
            }),
            direction: section.direction.to_array(),
            flipped: section.flipped,
            position: section.position,
        },
        thin_wall: thin.threshold,
    })
}

/// `section` with the changes in `params`, or why it cannot be changed in this way.
fn changed(section: SectionView, params: SectionParams) -> BrpResult<SectionView> {
    let SectionParams {
        enabled,
        axis,
        direction,
        flipped,
        position,
    } = params;
    if position.is_some_and(|position| !(0.0..=1.0).contains(&position)) {
        return Err(invalid(
            "A section's position is from 0 to 1 across the grid.".into(),
        ));
    }
    let along_axis = axis.map(|axis| {
        match axis {
            Axis::X => SectionAxis::X,
            Axis::Y => SectionAxis::Y,
            Axis::Z => SectionAxis::Z,
        }
        .unit()
    });
    let direction = match direction {
        Some(direction) => Some(Vec3::from(direction).try_normalize().ok_or_else(|| {
            invalid("A section's direction must be a vector that is not zero.".into())
        })?),
        None => along_axis,
    };
    Ok(SectionView {
        enabled: enabled.unwrap_or(section.enabled),
        flipped: flipped.unwrap_or(section.flipped),
        position: position.unwrap_or(section.position),
        direction: direction.unwrap_or(section.direction),
    })
}

/// The view of the preview for `mode`.
fn shown(mode: PreviewMode) -> PreviewView {
    match mode {
        PreviewMode::Shaded => PreviewView::Shaded,
        PreviewMode::StepCount => PreviewView::StepCount,
        PreviewMode::ThinWalls => PreviewView::ThinWalls,
        PreviewMode::Sign => PreviewView::Sign,
    }
}

/// The name of `view` in the protocol.
fn named(view: PreviewView) -> PreviewMode {
    match view {
        PreviewView::Shaded => PreviewMode::Shaded,
        PreviewView::StepCount => PreviewMode::StepCount,
        PreviewView::ThinWalls => PreviewMode::ThinWalls,
        PreviewView::Sign => PreviewMode::Sign,
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use distill_protocol::method;
    use serde_json::json;

    use super::*;

    fn world() -> World {
        let mut world = World::new();
        world.init_resource::<PreviewView>();
        world.init_resource::<SectionView>();
        world.insert_resource(ThinWalls {
            threshold: Some(0.5),
        });
        world
    }

    fn call(world: &mut World, params: Value) -> BrpResult {
        let request = json!({ "method": method::VIEW, "params": params });
        world.run_system_once_with(view, Some(request)).unwrap()
    }

    #[test]
    fn a_view_call_that_fails_changes_nothing() {
        let mut world = world();
        let params = json!({
            "mode": "thin_walls",
            "thin_wall": 2.0,
            "section": {"enabled": true, "position": 1.5},
        });
        let result = call(&mut world, params);
        let error = result.unwrap_err().message;
        assert!(error.contains("from 0 to 1"), "{error}");
        assert_eq!(*world.resource::<PreviewView>(), PreviewView::default());
        assert_eq!(*world.resource::<SectionView>(), SectionView::default());
        assert_eq!(world.resource::<ThinWalls>().threshold, Some(0.5));
    }

    #[test]
    fn a_view_call_that_succeeds_changes_everything_it_names() {
        let mut world = world();
        let params = json!({
            "mode": "thin_walls",
            "thin_wall": 2.0,
            "section": {"enabled": true, "position": 0.25},
        });
        call(&mut world, params).unwrap();
        assert_eq!(*world.resource::<PreviewView>(), PreviewView::ThinWalls);
        let section = world.resource::<SectionView>();
        assert!(section.enabled);
        assert_eq!(section.position, 0.25);
        assert_eq!(world.resource::<ThinWalls>().threshold, Some(2.0));
    }
}
