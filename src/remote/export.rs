//! `distill/export`: how far an export has got that a command started.

use bevy::prelude::*;
use bevy_remote::BrpResult;
use distill_protocol::{ExportParams, Outcome};
use serde_json::Value;

use super::{answer, failed, parse};
use crate::output::AgentExports;

pub(super) fn export(In(params): In<Option<Value>>, exports: Res<AgentExports>) -> BrpResult {
    let ExportParams { export } = parse(params)?;
    let exported = exports.result(export).map_err(|error| failed(&error))?;
    answer(exported.cloned().map(Outcome::from))
}
