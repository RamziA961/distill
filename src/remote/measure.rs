//! `distill/measure`: measures the field of the model, using `crate::measure`.

use bevy::{
    prelude::*,
    remote::{BrpError, BrpResult},
};
use distill_protocol::MeasureParams;
use serde_json::Value;

use super::{answer, invalid, parse, refused};
use crate::measure::MeasureError;

pub(super) fn measure(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: MeasureParams = parse(params)?;
    match world.run_system_cached_with(crate::measure::measure, params) {
        Ok(Ok(measurement)) => answer(measurement),
        Ok(Err(MeasureError::Invalid(message))) => Err(invalid(message)),
        Ok(Err(MeasureError::Refused(message))) => Err(refused(&message)),
        Ok(Err(MeasureError::Failed(message))) => Err(BrpError::internal(message)),
        Err(error) => Err(BrpError::internal(error.to_string())),
    }
}
