//! Measures the model: its size and volume, how far it is from a point to the surface, and where a
//! ray meets it. Agents ask for this with `distill/measure`, and the command line with
//! `distill measure`.
//!
//! The answers are computed on the CPU, from a copy of the field that is read back from the GPU as
//! for exports.

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::{FieldAt, SdfData, SdfPipeline};
use distill_core::{Aabb, Field, ModelUnit, SparseField};
use distill_protocol::{Bounds, Hit, MEASURE_LIMIT, MeasureParams, Measurement, Ray, Region, Size};

pub use reading::{Reading, Totals};

use crate::{lengths, object::OpenObject};

mod reading;
mod shape;

/// The [`Totals`] of the open model.
#[derive(Resource, Default)]
pub struct ModelTotals {
    /// `None` until they have been computed for the first time, and while no model is open.
    pub totals: Option<Totals>,
    /// The model and the step that they are of. This may differ from what is previewed for a
    /// frame after another step is chosen.
    pub of: Option<(Entity, FieldAt)>,
    /// Whether they are being computed again because the field has changed.
    pub updating: bool,
    /// While the section is on, the size of the rectangle around the solid where it is cut.
    pub section: Option<Vec2>,
}

/// Why something could not be measured.
#[derive(Debug, thiserror::Error)]
pub enum MeasureError {
    /// The request cannot be answered, because it asks for too much or for a step that does not
    /// exist.
    #[error("{0}")]
    Invalid(String),
    /// Nothing can be measured yet, because no object is open or its field has not been
    /// computed.
    #[error("{0}")]
    Refused(String),
    /// The field could not be read.
    #[error("{0}")]
    Failed(String),
}

/// Measures the field of the open model as `params` asks.
pub fn measure(
    In(params): In<MeasureParams>,
    models: Query<&SdfData, With<SdfPipeline>>,
    object: Option<Res<OpenObject>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> Result<Measurement, MeasureError> {
    let asked = [params.extents.len(), params.rays.len(), params.points.len()];
    if asked.iter().any(|&count| count > MEASURE_LIMIT) {
        return Err(MeasureError::Invalid(format!(
            "At most {MEASURE_LIMIT} extents, rays and points a measurement."
        )));
    }
    let sdf = models
        .iter()
        .next()
        .ok_or_else(|| MeasureError::Refused("No object is open.".into()))?;
    let at = match params.step {
        None => FieldAt::Result,
        Some(step) if step < sdf.steps() => FieldAt::Step(step),
        Some(step) => {
            return Err(MeasureError::Invalid(format!(
                "There is no step {step}: the pipeline has {} steps, counted from 0.",
                sdf.steps()
            )));
        }
    };
    let read = read_field(sdf, at, &device, &queue)?;
    let field = Field::sparse(&read);
    let model_unit = object.and_then(|object| object.model_unit());
    Ok(answer_with(&field, &params, model_unit))
}

/// The field `at` of `sdf`, copied to the CPU.
pub(crate) fn read_field(
    sdf: &SdfData,
    at: FieldAt,
    device: &RenderDevice,
    queue: &RenderQueue,
) -> Result<SparseField, MeasureError> {
    sdf.read_back_at(at, device, queue)
        .ok_or_else(|| MeasureError::Refused("The model's field is not computed yet.".into()))?
        .map_err(|error| MeasureError::Failed(error.to_string()))
}

fn answer_with(
    field: &Field,
    params: &MeasureParams,
    model_unit: Option<ModelUnit>,
) -> Measurement {
    Measurement {
        extents: params
            .extents
            .iter()
            .map(|region| {
                let found = field.extent(&region_box(region))?;
                Some(Bounds::new(found.min.to_array(), found.max.to_array()))
            })
            .collect(),
        rays: params
            .rays
            .iter()
            .map(|Ray { origin, direction }| {
                field
                    .ray(Vec3::from(*origin), Vec3::from(*direction))
                    .into_iter()
                    .map(|hit| Hit {
                        point: hit.point.to_array(),
                        distance: hit.distance,
                        entering: hit.entering,
                        normal: field.normal(hit.point).map(|normal| normal.to_array()),
                    })
                    .collect()
            })
            .collect(),
        distances: params
            .points
            .iter()
            .map(|point| field.sample(Vec3::from(*point)))
            .collect(),
        volume: params.volume.then(|| field.volume()),
        shape: params.shape.then(|| shape::shape(field)),
        size: model_unit
            .zip(field.extent(&field.grid.bounds()))
            .map(|(model_unit, bounds)| {
                let Vec3 { x, y, z } = bounds.extent() * model_unit.length();
                let unit = lengths::for_client(model_unit.unit());
                Size { x, y, z, unit }
            }),
        voxel_size: field.grid.voxel_size,
    }
}

/// The region as a box, whose open sides are at infinity.
pub(crate) fn region_box(region: &Region) -> Aabb {
    let side =
        |given: [Option<f32>; 3], open: f32| Vec3::from(given.map(|value| value.unwrap_or(open)));
    Aabb::new(
        side(region.min, f32::NEG_INFINITY),
        side(region.max, f32::INFINITY),
    )
}

#[cfg(test)]
mod tests {
    use distill_core::SdfGrid;

    use super::*;

    /// A sphere of radius 1 at the origin, on a grid from -2 to 2.
    fn sphere() -> (SdfGrid, Vec<f32>) {
        let grid = SdfGrid {
            min: Vec3::splat(-2.0),
            voxel_size: 0.0625,
            resolution: UVec3::splat(64),
        };
        let values = grid
            .indices()
            .map(|index| grid.voxel_center(index).length() - 1.0)
            .collect();
        (grid, values)
    }

    #[test]
    fn each_crossing_gives_the_normal_out_of_the_solid() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        let asked = MeasureParams {
            rays: vec![Ray {
                origin: [-1.5, 0.3, 0.0],
                direction: [1.0, 0.0, 0.0],
            }],
            ..default()
        };
        let hits = &answer_with(&field, &asked, None).rays[0];
        assert_eq!(hits.len(), 2);
        for hit in hits {
            // On a sphere at the origin, the outward direction is the one away from the centre.
            let out = Vec3::from(hit.point).normalize();
            let normal = Vec3::from(hit.normal.unwrap());
            assert!(normal.dot(out) > 0.999, "{normal} at {:?}", hit.point);
        }
    }

    /// If there is no solid, everything else that was asked is still answered.
    #[test]
    fn nothing_is_in_no_pieces() {
        let (grid, values) = sphere();
        let outside: Vec<f32> = values.iter().map(|value| value.abs() + 1.0).collect();
        let field = Field::new(grid, &outside).unwrap();
        let asked = MeasureParams {
            shape: true,
            volume: true,
            ..default()
        };
        let answer = answer_with(&field, &asked, None);
        assert_eq!(answer.shape.unwrap().piece_count, 0);
        assert_eq!(answer.volume, Some(0.0));
    }

    #[test]
    fn a_closed_hollow_is_a_space() {
        let (grid, values) = sphere();
        let hollow: Vec<f32> = values.iter().map(|d| d.max(-d - 0.3)).collect();
        let asked = MeasureParams {
            shape: true,
            ..default()
        };
        let spaces = |values: &[f32]| {
            let shape = answer_with(&Field::new(grid, values).unwrap(), &asked, None).shape;
            let shape = shape.unwrap();
            (shape.space_count, shape.spaces.len())
        };
        assert_eq!(spaces(&values), (0, 0));
        assert_eq!(spaces(&hollow), (1, 1));
    }

    #[test]
    fn the_volume_is_given_only_when_asked_for() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        assert_eq!(
            answer_with(&field, &MeasureParams::default(), None).volume,
            None
        );
        let asked = MeasureParams {
            volume: true,
            ..default()
        };
        let volume = answer_with(&field, &asked, None).volume.unwrap();
        let exact = 4.0 / 3.0 * std::f32::consts::PI;
        assert!((volume - exact).abs() < exact * 0.01, "{volume}");
    }
}
