//! `distill/measure`: questions about the model's field, answered on the CPU from a copy
//! read back from the GPU, as exports read it.

use bevy::{
    prelude::*,
    remote::{BrpError, BrpResult},
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::{FieldAt, SdfData, SdfPipeline};
use distill_core::{Aabb, Field};
use distill_protocol::{Bounds, Hit, MEASURE_LIMIT, MeasureParams, Measurement, Ray, Region};
use serde_json::Value;

use super::{answer, invalid, parse, refused};

pub(super) fn measure(
    In(params): In<Option<Value>>,
    models: Query<&SdfData, With<SdfPipeline>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> BrpResult {
    let params: MeasureParams = parse(params)?;
    let asked = [params.extents.len(), params.rays.len(), params.points.len()];
    if asked.iter().any(|&count| count > MEASURE_LIMIT) {
        return Err(invalid(format!(
            "At most {MEASURE_LIMIT} extents, rays and points a measurement."
        )));
    }
    let sdf = models
        .iter()
        .next()
        .ok_or_else(|| refused("No object is open."))?;
    let at = match params.step {
        None => FieldAt::Result,
        Some(step) if step < sdf.steps() => FieldAt::Step(step),
        Some(step) => {
            return Err(invalid(format!(
                "There is no step {step}: the pipeline has {} steps, counted from 0.",
                sdf.steps()
            )));
        }
    };
    let values = sdf
        .read_back_at(at, &device, &queue)
        .ok_or_else(|| refused("The model's field is not computed yet."))?
        .map_err(BrpError::internal)?;
    let field = Field::new(sdf.grid, &values)
        .ok_or_else(|| BrpError::internal("The field read back does not fit its grid."))?;
    answer(answer_with(&field, &params))
}

fn answer_with(field: &Field, params: &MeasureParams) -> Measurement {
    Measurement {
        extents: params
            .extents
            .iter()
            .map(|region| {
                let found = field.extent(&aabb(region))?;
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
                    })
                    .collect()
            })
            .collect(),
        distances: params
            .points
            .iter()
            .map(|point| field.sample(Vec3::from(*point)))
            .collect(),
    }
}

/// The region as a box, with its open sides at infinity.
fn aabb(region: &Region) -> Aabb {
    let side =
        |given: [Option<f32>; 3], open: f32| Vec3::from(given.map(|value| value.unwrap_or(open)));
    Aabb::new(
        side(region.min, f32::NEG_INFINITY),
        side(region.max, f32::INFINITY),
    )
}
