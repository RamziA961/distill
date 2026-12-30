//! Exports while the window keeps drawing.

use std::ops::ControlFlow;

use bevy::{
    prelude::*,
    render::renderer::RenderDevice,
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use distill_gpu::PendingSparseRead;

use super::{
    ExportRequest, Exported, Exporting,
    closing::{Closing, closed_first},
    start_export,
};
use crate::{error::UserError, files::Writer};

/// An export that goes on by itself, as long as [`Self::advance`] is called in each frame. It
/// never waits for the GPU, and makes and writes the files on another thread. Dropping it stops
/// it.
pub struct Background(Stage);

enum Stage {
    /// Reading the result back from the GPU.
    Reading(Box<(Exporting, Writer)>),
    /// Making and writing the files.
    Writing(Task<Finished>, Closing),
}

/// What an export wrote, or why it failed, and the writer, which knows the files it wrote.
pub type Finished = (Result<Exported, UserError>, Writer);

impl Background {
    /// Starts to export what `request` asks for. The files are written with `writer`.
    pub fn start(
        world: &mut World,
        request: ExportRequest,
        writer: Writer,
    ) -> Result<Self, UserError> {
        let exporting = start_export(world, request)?;
        Ok(Self(Stage::Reading(Box::new((exporting, writer)))))
    }

    /// Goes on as far as possible without waiting, and returns the result once it is done.
    pub fn advance(self, device: &RenderDevice) -> ControlFlow<Finished, Self> {
        match self.0 {
            Stage::Reading(reading) => match reading.0.is_ready(device) {
                Ok(false) => ControlFlow::Continue(Self(Stage::Reading(reading))),
                Ok(true) => {
                    let (exporting, mut writer) = *reading;
                    let closing = exporting.closing.clone();
                    let write = async move {
                        let read = PendingSparseRead::finish;
                        (exporting.finish(&mut writer, read).await, writer)
                    };
                    let task = AsyncComputeTaskPool::get().spawn(write);
                    ControlFlow::Continue(Self(Stage::Writing(task, closing)))
                }
                Err(error) => ControlFlow::Break((Err(error), reading.1)),
            },
            Stage::Writing(mut task, closing) => match block_on(poll_once(&mut task)) {
                Some(finished) => ControlFlow::Break(finished),
                None => ControlFlow::Continue(Self(Stage::Writing(task, closing))),
            },
        }
    }

    /// Lets files that are being written finish, which the app does before it closes, and returns
    /// what was written. An export that has not got that far is dropped.
    pub fn finish_writing(self) -> Result<Exported, UserError> {
        match self.0 {
            Stage::Reading(_) => Err(closed_first()),
            Stage::Writing(task, closing) => {
                closing.begin();
                block_on(task).0
            }
        }
    }
}
