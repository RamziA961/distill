//! Reads a field back from the GPU, together with the size and volume of its solid.

use std::sync::Arc;

use bevy::{
    render::renderer::RenderDevice,
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use distill_core::{Aabb, Field, SparseField, TriangleMesh};
use distill_gpu::PendingSparseRead;
use distill_gpu::ReadbackError;

/// A field that is being read. This does not wait for the GPU, and does not process the values
/// on the current thread. Each frame checks whether the copy has arrived. Another thread then
/// gets the values out of it and computes their [`Totals`].
pub enum Reading {
    Copying(Box<PendingSparseRead>),
    Totalling(Task<Result<ReadField, ReadbackError>>),
}

/// A field that has been read back, and its totals.
pub type ReadField = (Arc<SparseField>, Totals);

/// The size and volume of the solid in a field or a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Totals {
    /// The box around the solid, or `None` if there is no solid.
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

    /// The size and volume of a mesh.
    pub fn of_mesh(mesh: &TriangleMesh) -> Self {
        let bounds = (mesh.positions.iter()).fold(Aabb::EMPTY, |bounds, &p| bounds.grow(p));
        Self {
            bounds: (!bounds.is_empty()).then_some(bounds),
            volume: mesh.signed_volume(),
        }
    }
}

impl Reading {
    pub fn new(pending: PendingSparseRead) -> Self {
        Self::Copying(Box::new(pending))
    }

    /// Continues reading. Returns the field once it has arrived, or this read itself until then.
    pub fn advance(self, device: &RenderDevice) -> Result<Result<ReadField, ReadbackError>, Self> {
        match self {
            Self::Copying(pending) => match pending.is_ready(device.wgpu_device()) {
                Ok(false) => Err(Self::Copying(pending)),
                Ok(true) => Err(Self::Totalling(AsyncComputeTaskPool::get().spawn(
                    async move {
                        let read = Arc::new(pending.finish().await?);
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
