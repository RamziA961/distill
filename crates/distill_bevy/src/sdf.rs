//! The SDF an entity ends up with, which the preview, export and snapshots read.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::{
        render_resource::{Texture, TextureUsages},
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_core::SdfGrid;
use distill_gpu::{PendingRead, ReadbackError};

/// An entity's SDF: the grid it covers, in the mesh's space, and the image holding it. It is
/// the voxelized mesh after the entity's [`crate::SdfPipeline`], if it has one.
#[derive(Component, Debug)]
pub struct SdfData {
    pub grid: SdfGrid,
    /// The pipeline's result, which export and snapshots read.
    pub sdf: Handle<Image>,
    /// What the preview draws: the result, or the output of the step
    /// [`crate::SdfPipeline::preview`] chooses.
    pub preview: Handle<Image>,
    /// How steep the result is, as `distill_gpu::SteepnessCheck` measures it: about 1 for
    /// a true distance; over 1, a script has made the field steeper than a distance, so its
    /// values overstate how far the surface is. 1 until it has been measured.
    pub steepness: f32,
    /// How steep the field the preview draws is, as `steepness` is of the result, except
    /// that a field a run has been asked to write counts as [`crate::MAX_MARCH_STEEPNESS`]
    /// until a measure of what it now holds is back, so the preview never marches it by an
    /// old measure. `steepness` keeps the last measure meanwhile.
    pub preview_steepness: f32,
    /// The texture behind `sdf`, set once the GPU has been asked to fill it.
    pub(crate) texture: Option<Texture>,
    /// The texture of the voxelized mesh the pipeline starts from, set with `texture`.
    pub(crate) source_texture: Option<Texture>,
    /// The texture holding each step's result, by step, as the last run left them; a step
    /// that does not run holds its input's.
    pub(crate) step_textures: Vec<Texture>,
}

/// Which of a pipeline's fields: the voxelized mesh it starts from, a step's result, or the
/// pipeline's result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldAt {
    Source,
    /// As the step, counted from 0, leaves it.
    Step(usize),
    #[default]
    Result,
}

impl SdfData {
    pub fn is_computed(&self) -> bool {
        self.texture.is_some()
    }

    /// How many steps' results there are to read back.
    pub fn steps(&self) -> usize {
        self.step_textures.len()
    }

    /// Copies the SDF back to the CPU, blocking until the GPU is done. `None` until the
    /// SDF is computed.
    pub fn read_back(
        &self,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<Vec<f32>, ReadbackError>> {
        self.read_back_at(FieldAt::Result, device, queue)
    }

    /// Copies the field `at` back to the CPU, blocking until the GPU is done. `None` until
    /// the SDF is computed, or for a step there is not.
    pub fn read_back_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<Vec<f32>, ReadbackError>> {
        Some(distill_gpu::read_sdf(
            device.wgpu_device(),
            queue,
            self.texture_at(at)?,
            &self.grid,
        ))
    }

    /// Starts copying the field `at` back to the CPU, without waiting for the GPU: see
    /// [`PendingRead`]. `None` until the SDF is computed, or for a step there is not.
    pub fn start_read_back_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<PendingRead> {
        Some(distill_gpu::start_read_sdf(
            device.wgpu_device(),
            queue,
            self.texture_at(at)?,
            &self.grid,
        ))
    }

    fn texture_at(&self, at: FieldAt) -> Option<&Texture> {
        match at {
            FieldAt::Source => self.source_texture.as_ref(),
            FieldAt::Step(step) => self.step_textures.get(step),
            FieldAt::Result => self.texture.as_ref(),
        }
    }
}

/// An empty SDF image for `grid`, with `usage` added to what distill_gpu's passes need,
/// sampled linearly. Only the render world holds it; its data never exists on the CPU.
pub(crate) fn sdf_image(grid: &SdfGrid, usage: TextureUsages) -> Image {
    let mut descriptor = distill_gpu::sdf_texture_descriptor(grid);
    descriptor.usage |= usage;
    let mut image = Image::new_uninit(
        descriptor.size,
        descriptor.dimension,
        descriptor.format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor = descriptor;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}
