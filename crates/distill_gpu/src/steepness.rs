//! Measures how steep a field is, which tells the preview how far it can trust the field's
//! distances.

use distill_script::shaders::ShaderError;

use crate::{ReadbackError, SparseSdf, field_pass::FieldPass, readback::WordProbe, shaders};

/// Must match `@workgroup_size` in `steepness.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Measures how steep fields are at their surface, so that the preview can draw them without gaps.
///
/// To draw a field, the preview moves along each ray by the distance that the field gives. A script
/// can make a field steeper than a real distance, for example by adding noise. The distances are
/// then too long, and a ray could jump through a thin wall. The preview divides them by the
/// steepness to be safe.
///
/// The steepness is the most that the value changes over the width of a voxel. It is about 1 for a
/// real distance, and 2 for a field twice as steep. Values that are not finite are ignored.
/// [`shaders::steepness`](crate::shaders::steepness) explains how it is measured.
pub struct SteepnessCheck(FieldPass);

impl SteepnessCheck {
    /// Compiles the shader and builds its passes. Do this once.
    pub async fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        FieldPass::new(
            device,
            shaders::STEEPNESS,
            "distill steepness",
            &["main"],
            1,
        )
        .await
        .map(Self)
    }

    /// Records measuring each of `fields`. Read the answers from the [`SteepnessProbe`] once the
    /// encoder is submitted. Returns `None` if there are no fields.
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

/// The answers of a [`SteepnessCheck`], while they are on their way from the GPU: one for each
/// field, in the order in which they were given. See [Getting an answer from the
/// GPU](crate#getting-an-answer-from-the-gpu).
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
