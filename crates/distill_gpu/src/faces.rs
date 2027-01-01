//! Checks whether a field fits its grid, or whether the solid is cut off at an edge.

use distill_core::{Aabb, SdfGrid};
use distill_script::shaders::ShaderError;
use glam::UVec3;

use crate::{ReadbackError, SparseSdf, field_pass::FieldPass, readback::WordProbe, shaders};

/// Must match `@workgroup_size` of `faces` in `faces.wesl`.
const FACE_WORKGROUP_SIZE: u32 = 8;
/// Must match `@workgroup_size` of `solid` in `faces.wesl`.
const SOLID_WORKGROUP_SIZE: u32 = 4;
/// The size of `Found` in `faces.wesl`. It holds six face keys, six keys for one voxel past the
/// faces, then the three lowest and the three highest indices.
const FOUND_WORDS: usize = 18;

/// The lowest value of a field on each face of its grid, in the order -x, +x, -y, +y, -z, +z. A
/// value below zero means that the solid reaches that face and is cut off there.
pub type FaceMinimums = [f32; 6];

/// How a field meets the edges of its grid. A [`FaceCheck`] finds this.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceReport {
    /// The lowest value on each face.
    pub lowest: FaceMinimums,
    /// The lowest value one voxel past each face. It is estimated by continuing in a straight
    /// line from the voxel inside the face through the one on it. On a grid one voxel thick, it
    /// is infinite.
    pub past: FaceMinimums,
    /// The range of voxels inside the solid, from the lowest index along each axis to one past
    /// the highest, or `None` if there are none. Only the sign of each value is used, so this is
    /// right however steep the field is, and wherever its values away from the surface come
    /// from.
    pub solid: Option<(UVec3, UVec3)>,
}

impl FaceReport {
    /// Whether any voxel on face `face` is inside the solid, so that the solid reaches that face
    /// and is cut off there. Faces are in the order of [`FaceMinimums`].
    pub fn touches(&self, face: usize) -> bool {
        self.lowest[face] < 0.0
    }

    /// Whether the field falls below zero within one voxel past face `face`, without reaching
    /// the face itself. This usually means that there is a surface just outside the grid.
    pub fn heads_past(&self, face: usize) -> bool {
        !self.touches(face) && self.past[face] < 0.0
    }

    /// The box that the voxels inside the solid fill, in model units, from the low side of the
    /// lowest voxel to the high side of the highest. `grid` must be the grid that was checked.
    pub fn solid_bounds(&self, grid: &SdfGrid) -> Option<Aabb> {
        self.solid.map(|(min, max)| {
            Aabb::new(
                grid.min + min.as_vec3() * grid.voxel_size,
                grid.min + max.as_vec3() * grid.voxel_size,
            )
        })
    }
}

/// Checks whether a field fits its grid.
///
/// The rough look that chooses the grid can miss fine detail. After the real run, the app uses this
/// to find out whether the solid reaches an edge of the grid and is cut off there. If so, it runs
/// the steps again on a larger grid. The check also finds the exact box around the solid.
pub struct FaceCheck(FieldPass);

impl FaceCheck {
    /// Compiles the shader and builds its passes. Do this once.
    pub async fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        FieldPass::new(
            device,
            shaders::FACES,
            "distill faces",
            &["faces", "solid"],
            FOUND_WORDS,
        )
        .await
        .map(Self)
    }

    /// Records checking `field`. Read the answer from the [`FaceProbe`] once the encoder is
    /// submitted.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        field: &SparseSdf,
    ) -> FaceProbe {
        let n = field.grid().resolution;
        let side = n.max_element().div_ceil(FACE_WORKGROUP_SIZE);
        let workgroups = [
            UVec3::new(side, side, 6),
            n.map(|n| n.div_ceil(SOLID_WORKGROUP_SIZE)),
        ];
        let readback = self.0.readback(device, 1);
        self.0
            .record(device, encoder, field, &workgroups, &readback, 0);
        FaceProbe(WordProbe::new(readback))
    }
}

/// The answer of a [`FaceCheck`], while it is on its way from the GPU. See [Getting an answer from
/// the GPU](crate#getting-an-answer-from-the-gpu).
#[derive(Clone, Debug)]
pub struct FaceProbe(WordProbe);

impl FaceProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        self.0.start();
    }

    /// The result if it has arrived. This does not wait.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<FaceReport, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| report(&words)))
    }

    /// Waits for the result. This is for tests and for tools that can block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<FaceReport, ReadbackError> {
        self.0.wait(device).map(|words| report(&words))
    }
}

/// Reads the words of `Found` in `faces.wesl`.
fn report(words: &[u32]) -> FaceReport {
    let solid_max = UVec3::from_slice(&words[15..18]);
    FaceReport {
        lowest: std::array::from_fn(|face| from_key(!words[face])),
        past: std::array::from_fn(|face| from_key(!words[6 + face])),
        solid: (solid_max.x != 0).then(|| (!UVec3::from_slice(&words[12..15]), solid_max)),
    }
}

/// The float that `order_key` in `faces.wesl` turns into `key`. A face with no voxels has a key
/// with all bits set, and gives infinity.
pub(crate) fn from_key(key: u32) -> f32 {
    if key == u32::MAX {
        return f32::INFINITY;
    }
    let bits = if key & 0x8000_0000 != 0 {
        key & 0x7fff_ffff
    } else {
        !key
    };
    f32::from_bits(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrors `order_key` in `faces.wesl`.
    fn order_key(value: f32) -> u32 {
        let bits = value.to_bits();
        if bits & 0x8000_0000 != 0 {
            !bits
        } else {
            bits | 0x8000_0000
        }
    }

    #[test]
    fn keys_sort_as_the_floats_do_and_come_back() {
        let values = [-3.5, -1.0, -0.0, 0.0, 1e-6, 2.0, 7.25];
        for pair in values.windows(2) {
            assert!(order_key(pair[0]) <= order_key(pair[1]), "{pair:?}");
        }
        for value in values {
            assert_eq!(from_key(order_key(value)), value);
        }
        // This is the key of a face that nothing was written to: cleared to zero, then inverted.
        assert_eq!(from_key(!0), f32::INFINITY);
    }

    /// The field's bindings, including its grid, belong to `sparse_field`, and are checked with
    /// it.
    #[test]
    fn kernel_validates() {
        shaders::compile(shaders::FACES).unwrap_or_else(|e| panic!("{e}"));
    }
}
