//! The SDF an entity ends up with, which the preview, export and snapshots read.

use std::sync::Arc;

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    platform::collections::HashMap,
    prelude::*,
    render::{
        render_resource::{CommandEncoder, Texture, TextureUsages},
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_core::SdfGrid;

use crate::preview::FieldBinding;
use distill_gpu::{
    BrickTally, Densifier, PendingRead, ReadbackError, Script, ScriptError, ScriptStep, SparseSdf,
    StepRunner,
};

/// The sparse fields of every pipeline, in the render world, by the image that stands for
/// each: the voxelized mesh's, written by the voxelizer, and the fields steps write. Only
/// the fields the preview draws are also written out dense, into their images.
#[derive(Resource, Default)]
pub(crate) struct SparseFields(pub(crate) HashMap<AssetId<Image>, Arc<SparseSdf>>);

/// What runs steps from one sparse field into another and writes fields out dense.
pub(crate) struct GpuSteps {
    runner: StepRunner,
    densifier: Densifier,
    /// What a step that cannot run does instead: pass its input through.
    identity: ScriptStep,
}

impl GpuSteps {
    pub(crate) fn new(device: &RenderDevice) -> Result<Self, String> {
        let device = device.wgpu_device();
        let runner = StepRunner::new(device).map_err(|e| e.to_string())?;
        let identity = Script::compile("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }")
            .and_then(|script| ScriptStep::new(device, &runner, &script, &[]))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            densifier: Densifier::new(device).map_err(|e| e.to_string())?,
            runner,
            identity,
        })
    }

    pub(crate) fn densifier(&self) -> &Densifier {
        &self.densifier
    }

    /// Records running `script` with `values` from `input` into `output`, and counting
    /// the bricks it asks for into `tally` if given. A script the GPU refuses passes its
    /// input through, and its error is returned.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run(
        &self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        script: &Script,
        values: &[(String, f64)],
        input: &SparseSdf,
        output: &SparseSdf,
        tally: Option<&mut BrickTally>,
    ) -> Result<(), ScriptError> {
        let device = device.wgpu_device();
        let values: Vec<_> = values.iter().map(|(n, v)| (n.as_str(), *v)).collect();
        let built = ScriptStep::new(device, &self.runner, script, &values);
        let step = built.as_ref().unwrap_or(&self.identity);
        self.runner.run(device, encoder, step, input, output);
        if let Some(tally) = tally {
            tally.record(encoder, output);
        }
        built.map(|_| ())
    }
}

impl std::fmt::Debug for GpuSteps {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("GpuSteps").finish_non_exhaustive()
    }
}

/// How a run computed its steps' outputs, so one it did not keep can be computed again as
/// it was: from the voxelized mesh's sparse field, by what runs steps, into fields of the
/// run's capacity, the cells past it left without a brick as in the run.
#[derive(Clone, Debug)]
pub(crate) struct Replay {
    pub(crate) source: Arc<SparseSdf>,
    pub(crate) steps: Arc<GpuSteps>,
    pub(crate) capacity: u32,
}

/// The render world's [`GpuSteps`], shared with the main world, which reads back steps'
/// outputs that were not kept.
#[derive(Resource, Clone)]
pub(crate) struct SharedSteps(pub(crate) Arc<GpuSteps>);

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
    /// How the last run computed its steps' outputs, to compute again one it did not keep.
    /// Set with `texture`.
    pub(crate) replay: Option<Replay>,
    /// The sparse field each image of the last run stands for: the voxelized mesh's and
    /// each field its steps wrote. The preview draws them.
    pub(crate) fields: std::collections::HashMap<AssetId<Image>, Arc<SparseSdf>>,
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
    /// The sparse field `preview` stands for, if a run has made it.
    pub(crate) fn preview_field(&self) -> FieldBinding {
        FieldBinding(self.fields.get(&self.preview.id()).cloned())
    }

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
        let Replay {
            source,
            steps,
            capacity,
        } = self.replay.clone()?;
        let spare = [(); 2].map(|()| {
            SparseSdf::new(device.wgpu_device(), &self.grid, capacity)
                .map(Arc::new)
                .expect("the run made fields as large")
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut input = source;
        let running = self.recipe[..=last].iter().flatten();
        for (index, (script, values)) in running.enumerate() {
            // Each writes the spare the one before did not, giving bricks to the cells the
            // run's did, which the step's input and its own corners alone decide. One the
            // GPU refuses passes its input through, as in the run.
            let output = spare[index % 2].clone();
            _ = steps.run(device, &mut encoder, script, values, &input, &output, None);
            input = output;
        }
        let texture = device.create_texture(&distill_gpu::sdf_texture_descriptor(&self.grid));
        steps.densifier().record(
            device.wgpu_device(),
            &mut encoder,
            &input,
            &texture.create_view(&Default::default()),
            0..u32::MAX,
            None,
        );
        queue.submit([encoder.finish()]);
        Some(texture)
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
