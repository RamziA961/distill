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
use distill_gpu::ReadbackError;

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
    /// The texture behind `sdf`, set once the GPU has been asked to fill it.
    pub(crate) texture: Option<Texture>,
}

impl SdfData {
    pub fn is_computed(&self) -> bool {
        self.texture.is_some()
    }

    /// Copies the SDF back to the CPU, blocking until the GPU is done. `None` until the
    /// SDF is computed.
    pub fn read_back(
        &self,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<Vec<f32>, ReadbackError>> {
        let texture = self.texture.as_ref()?;
        Some(distill_gpu::read_sdf(
            device.wgpu_device(),
            queue,
            texture,
            &self.grid,
        ))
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
