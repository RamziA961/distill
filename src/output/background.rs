//! Exports, and meshes for the window, that are made while the window keeps drawing.

use std::ops::ControlFlow;

use bevy::{
    prelude::*,
    render::renderer::RenderDevice,
    tasks::{AsyncComputeTaskPool, BoxedFuture, ConditionalSendFuture, Task, block_on, poll_once},
};
use distill_core::{TriangleMesh, parallel};
use distill_gpu::PendingSparseRead;

use super::{
    Copies, ExportRequest, Exported, ReadBack, export, start_copies, start_export, stop::Stop,
};
use crate::{error::UserError, files::Writer};

/// Work on the result that goes on by itself and ends with a `T`, as long as [`Self::advance`] is
/// called in each frame. It never waits for the GPU, and does the rest on another thread. In a browser,
/// which has only one, it pauses so that the page can draw. Dropping it stops it.
pub struct Background<T>(Stage<T>);

enum Stage<T> {
    /// Reading the result back from the GPU.
    Reading(Copies, Work<T>),
    /// Working on it, such as making and writing the files.
    Working(Task<T>, Stop),
}

/// What to do with the fields once they have been read, or with the error if they could not be.
type Work<T> = Box<
    dyn FnOnce(Result<Vec<ReadBack>, UserError>, Stop) -> BoxedFuture<'static, T> + Send + Sync,
>;

/// What an export wrote, or why it failed, and the writer, which knows the files it wrote.
pub type Finished = (Result<Exported, UserError>, Writer);

impl<T: Send + 'static> Background<T> {
    /// Goes on as far as possible without waiting, and returns the result once it is done.
    pub fn advance(self, device: &RenderDevice) -> ControlFlow<T, Self> {
        match self.0 {
            Stage::Reading(copies, work) => {
                let ready = copies.is_ready(device);
                if ready == Ok(false) {
                    return ControlFlow::Continue(Self(Stage::Reading(copies, work)));
                }
                let stop = Stop::default();
                let for_work = stop.clone();
                let task = AsyncComputeTaskPool::get().spawn(async move {
                    let fields = match ready {
                        Ok(_) => copies.read(PendingSparseRead::finish).await,
                        Err(error) => Err(error),
                    };
                    work(fields, for_work).await
                });
                ControlFlow::Continue(Self(Stage::Working(task, stop)))
            }
            Stage::Working(mut task, stop) => match block_on(poll_once(&mut task)) {
                Some(finished) => ControlFlow::Break(finished),
                None => ControlFlow::Continue(Self(Stage::Working(task, stop))),
            },
        }
    }
}

impl Background<Finished> {
    /// Starts to export what `request` asks for. The files are written with `writer`.
    pub fn export(
        world: &mut World,
        request: ExportRequest,
        mut writer: Writer,
    ) -> Result<Self, UserError> {
        let (copies, exporting) = start_export(world, request)?;
        let write: Work<Finished> = Box::new(|fields, stop| {
            Box::pin(async move {
                let written = match fields {
                    Ok(fields) => exporting.write(fields, &mut writer, &stop).await,
                    Err(error) => Err(error),
                };
                (written, writer)
            })
        });
        Ok(Self(Stage::Reading(copies, write)))
    }

    /// Asks the export to stop, and to end with the error `why`. If it has not begun to make the
    /// files yet, it ends at once, and this returns the error. Otherwise, this returns the export,
    /// which may still take a moment to stop, or finish after all. [`Stop`] says when.
    #[cfg(not(target_family = "wasm"))]
    pub fn stop(self, why: UserError) -> Result<Self, UserError> {
        match &self.0 {
            Stage::Reading(..) => Err(why),
            Stage::Working(_, stop) => {
                stop.ask(why);
                Ok(self)
            }
        }
    }

    /// Lets files that are being written finish, which the app does before it closes, and returns
    /// what was written. An export that has not got that far is dropped.
    pub fn finish_writing(self) -> Result<Exported, UserError> {
        let why = UserError::new("Nothing was exported: distill was closed first.");
        match self.0 {
            Stage::Reading(..) => Err(why),
            Stage::Working(task, stop) => {
                stop.ask(why);
                block_on(task).0
            }
        }
    }
}

impl<T: Send + 'static> Background<Result<T, UserError>> {
    /// Starts to make the mesh that an export would write, in model units, with `sharp_edges` or
    /// not. Nothing is written: `use_mesh` gets the mesh, and can go on working in the background.
    pub fn mesh<Used: ConditionalSendFuture<Output = T> + 'static>(
        world: &mut World,
        sharp_edges: bool,
        use_mesh: impl FnOnce(TriangleMesh) -> Used + Send + Sync + 'static,
    ) -> Result<Self, UserError> {
        let copies = start_copies(world, sharp_edges)?;
        let make: Work<Result<T, UserError>> = Box::new(move |fields, _| {
            Box::pin(async move {
                // Work that was dropped stops where it pauses.
                parallel::pause().await;
                let read = fields?.swap_remove(0);
                let mesh = export::mesh(&read).await?;
                // The fields can be much larger than the mesh.
                drop(read);
                if mesh.is_empty() {
                    return Err(UserError::new(
                        "Nothing to export: the result has no surface.",
                    ));
                }
                parallel::pause().await;
                Ok(use_mesh(mesh).await)
            })
        });
        Ok(Self(Stage::Reading(copies, make)))
    }
}
