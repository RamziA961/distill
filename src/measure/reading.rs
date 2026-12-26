//! A field on its way back from the GPU, and the size and volume of its solid.

use std::sync::Arc;

use bevy::{
    render::renderer::RenderDevice,
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use distill_bevy::{PendingSparseRead, ReadbackError};
use distill_core::{Aabb, Field, SparseField};

/// A read of a field, which neither waits for the GPU nor works through the values on this
/// thread: the copy is checked for each frame, and once it arrives another thread takes the
/// values out of it and works out their [`Totals`].
pub enum Reading {
    Copying(Box<PendingSparseRead>),
    Totalling(Task<Result<ReadField, ReadbackError>>),
}

/// A field read back, and its totals.
pub type ReadField = (Arc<SparseField>, Totals);

/// The size and volume of a field's solid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Totals {
    /// The box around the solid, `None` when there is no solid.
    pub bounds: Option<Aabb>,
    pub volume: f32,
}

impl Totals {
    fn of(field: &Field) -> Self {
        Self {
            bounds: field.extent(&field.grid.bounds()),
            volume: field.volume(),
        }
    }
}

impl Reading {
    pub fn new(pending: PendingSparseRead) -> Self {
        Self::Copying(Box::new(pending))
    }

    /// Moves the read along: the field once it is in, or itself until then.
    pub fn advance(self, device: &RenderDevice) -> Result<Result<ReadField, ReadbackError>, Self> {
        match self {
            Self::Copying(pending) => match pending.is_ready(device.wgpu_device()) {
                Ok(false) => Err(Self::Copying(pending)),
                Ok(true) => Err(Self::Totalling(AsyncComputeTaskPool::get().spawn(
                    async move {
                        let read = Arc::new(pending.finish()?);
                        let totals = Totals::of(&Field::sparse(&read));
                        Ok((read, totals))
                    },
                ))),
                Err(error) => Ok(Err(error)),
            },
            Self::Totalling(mut task) => match block_on(poll_once(&mut task)) {
                None => Err(Self::Totalling(task)),
                Some(read) => Ok(read),
            },
        }
    }
}
