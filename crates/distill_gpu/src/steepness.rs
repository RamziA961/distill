//! How steep a field is, so that what marches it can tell how far its values can be
//! trusted as distances.

use crate::{
    ReadbackError, SparseSdf,
    field_pass::FieldPass,
    readback::WordProbe,
    shaders::{self, ShaderError},
};

/// Must match `@workgroup_size` in `steepness.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Finds how steep sparse fields are: the most each one's value changes per voxel width,
/// the larger of the biggest change to a neighbour along an axis and the length of the
/// field's gradient, however it slopes across the axes. A true distance is about 1; a
/// field a script made twice as steep is 2, and marching it by its values would step twice
/// as far as is safe. Values that are not finite are left out. `steepness.wesl` says why
/// both measures are taken.
pub struct SteepnessCheck(FieldPass);

impl SteepnessCheck {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        FieldPass::new(
            device,
            shaders::STEEPNESS,
            "distill steepness",
            &["main"],
            1,
        )
        .map(Self)
    }

    /// Records passes that find how steep each of `fields` is, in order. Once the encoder
    /// is submitted, [`SteepnessProbe::start`] reads the result back. `None` without
    /// fields.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        fields: &[&SparseSdf],
    ) -> Option<SteepnessProbe> {
        if fields.is_empty() {
            return None;
        }
        let readback = self.0.readback(device, fields.len());
        for (slot, field) in fields.iter().enumerate() {
            let groups = field.grid().resolution.map(|n| n.div_ceil(WORKGROUP_SIZE));
            self.0
                .record(device, encoder, field, &[groups], &readback, slot);
        }
        Some(SteepnessProbe(WordProbe::new(readback)))
    }
}

/// A [`SteepnessCheck`] on its way back from the GPU: how steep each field is, in the
/// order they were given. Call [`Self::start`] once the encoder it was recorded into is
/// submitted, then [`Self::poll`] until it gives the result.
#[derive(Clone, Debug)]
pub struct SteepnessProbe(WordProbe);

impl SteepnessProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        self.0.start();
    }

    /// The result once it is back, without waiting for it.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<f32>, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| floats(&words)))
    }

    /// Waits for the result. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<Vec<f32>, ReadbackError> {
        self.0.wait(device).map(|words| floats(&words))
    }
}

fn floats(words: &[u32]) -> Vec<f32> {
    words.iter().copied().map(f32::from_bits).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The field's bindings, its grid among them, are `sparse_field`'s, checked with it.
    #[test]
    fn kernel_validates() {
        shaders::compile(shaders::STEEPNESS).unwrap_or_else(|e| panic!("{e}"));
    }
}
