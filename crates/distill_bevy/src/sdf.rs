//! The SDF an entity ends up with, which the preview, export and snapshots read.

use std::sync::Arc;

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
use distill_gpu::{PendingRead, ReadbackError, Script, ScriptStep};

/// What a step of a pipeline computes, so its output can be computed again when it is not
/// kept: its script and values, or `None` for a step that passes its input through.
pub(crate) type StepRecipe = Option<(Arc<Script>, Vec<(String, f64)>)>;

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
    /// What each step of the last run computes, by step, to compute a step's output again
    /// when it is not kept.
    pub(crate) recipe: Arc<[StepRecipe]>,
    /// The outputs of steps the last run kept, by the step that wrote them: the result's and
    /// the previewed step's. Others are computed again from the voxelized mesh when read.
    pub(crate) kept: Vec<(usize, Texture)>,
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
        self.recipe.len()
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

    /// Copies the field `at` back to the CPU, blocking until the GPU is done. A step's output
    /// that is not kept is computed again first, which builds each step's pipeline. `None` until the SDF is computed, or for a
    /// step there is not.
    pub fn read_back_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<Vec<f32>, ReadbackError>> {
        Some(distill_gpu::read_sdf(
            device.wgpu_device(),
            queue,
            &*self.texture_at(at, device, queue)?,
            &self.grid,
        ))
    }

    /// Starts copying the field `at` back to the CPU, without waiting for the GPU: see
    /// [`PendingRead`]. A step's output that is not kept is computed again first, which
    /// builds each step's pipeline on the calling thread. `None`
    /// until the SDF is computed, or for a step there is not.
    pub fn start_read_back_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<PendingRead> {
        Some(distill_gpu::start_read_sdf(
            device.wgpu_device(),
            queue,
            &*self.texture_at(at, device, queue)?,
            &self.grid,
        ))
    }

    /// The texture holding the field `at`, computed again from the voxelized mesh if it is a
    /// step's that is not kept.
    fn texture_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Texture> {
        self.texture.as_ref()?;
        let step = match at {
            FieldAt::Source => return self.source_texture.clone(),
            FieldAt::Result => return self.texture.clone(),
            FieldAt::Step(step) => step,
        };
        if step >= self.recipe.len() {
            return None;
        }
        // The last step up to it that runs wrote its output; without one, it is the mesh.
        let Some(last) = (0..=step).rev().find(|&s| self.recipe[s].is_some()) else {
            return self.source_texture.clone();
        };
        if let Some((_, texture)) = self.kept.iter().find(|(s, _)| *s == last) {
            return Some(texture.clone());
        }
        // From the voxelized mesh, never from a kept output: a run asked for since the last
        // one heard of may be writing those over with its own steps' outputs.
        let mut input = self.source_texture.clone()?;
        let mut descriptor = distill_gpu::sdf_texture_descriptor(&self.grid);
        descriptor.usage |= TextureUsages::COPY_DST;
        let spare = [
            device.create_texture(&descriptor),
            device.create_texture(&descriptor),
        ];
        let mut encoder = device.create_command_encoder(&Default::default());
        let running = self.recipe[..=last].iter().flatten();
        for (index, (script, values)) in running.enumerate() {
            // Each writes the spare the one before did not.
            let output = spare[index % 2].clone();
            let values: Vec<_> = values.iter().map(|(n, v)| (n.as_str(), *v)).collect();
            match ScriptStep::new(device.wgpu_device(), script, &values) {
                Ok(run) => run.run(
                    device.wgpu_device(),
                    &mut encoder,
                    &self.grid,
                    &input.create_view(&Default::default()),
                    &output.create_view(&Default::default()),
                ),
                // As the run that computed it passed its input through.
                Err(_) => encoder.copy_texture_to_texture(
                    input.as_image_copy(),
                    output.as_image_copy(),
                    input.size(),
                ),
            }
            input = output;
        }
        queue.submit([encoder.finish()]);
        Some(input)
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
