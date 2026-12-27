//! Measures how steep a field is. This tells anything that marches rays through the field how
//! far its values can be trusted as distances.

use crate::{
    ReadbackError, SparseSdf,
    field_pass::FieldPass,
    readback::WordProbe,
    shaders::{self, ShaderError},
};

/// Must match `@workgroup_size` in `steepness.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Finds how steep sparse fields are. The steepness of a field is the most that its value
/// changes over the width of a voxel. Two measures are taken, and the larger counts: the biggest
/// change between neighbours along an axis, and the length of the field's gradient, which also
/// covers slopes across the axes. `steepness.wesl` explains why both are needed.
///
/// A true distance has a steepness of about 1. If a script makes a field twice as steep, its
/// steepness is 2, and a ray that trusted its values would step twice as far as is safe. Values
/// that are not finite are ignored.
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

    /// Records the passes that find how steep each of `fields` is, in order. Once the encoder is
    /// submitted, call [`SteepnessProbe::start`] to read the result back. Returns `None` if
    /// there are no fields.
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

/// The result of a [`SteepnessCheck`] while it is read back from the GPU: the steepness of each
/// field, in the order in which the fields were given. Call [`Self::start`] once the encoder is
/// submitted, then [`Self::poll`] until it gives the result.
#[derive(Clone, Debug)]
pub struct SteepnessProbe(WordProbe);

impl SteepnessProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        self.0.start();
    }

    /// The result if it has arrived. This does not wait.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<f32>, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| floats(&words)))
    }

    /// Waits for the result. This is for tests and for tools that can block.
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

    /// The field's bindings, including its grid, belong to `sparse_field`, and are checked with
    /// it.
    #[test]
    fn kernel_validates() {
        shaders::compile(shaders::STEEPNESS).unwrap_or_else(|e| panic!("{e}"));
    }
}
