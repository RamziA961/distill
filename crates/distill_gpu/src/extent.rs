//! Finds how far a field reaches, from only the corners of its cells. A rough look at a pipeline
//! uses this to choose the grid for the real run.

use distill_core::{Aabb, BRICK, SdfGrid};
use distill_script::shaders::ShaderError;
use glam::Vec3;

use crate::{
    ReadbackError, SparseSdf,
    faces::{FaceMinimums, from_key},
    field_pass::FieldPass,
    readback::WordProbe,
    shaders, sparse,
};

/// Must match `@workgroup_size` of `extent` in `extent.wesl`.
const WORKGROUP_SIZE: u32 = 4;
/// The size of `Found` in `extent.wesl`. It holds six face keys, then the lowest and highest
/// points of two boxes: the solid's, and the one near a surface. Each point takes three words.
const FOUND_WORDS: usize = 18;

/// How far a field reaches, as far as the corners of its cells show. An [`ExtentCheck`] finds this.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerExtent {
    /// The lowest corner value on each face of the grid, in model units. The order is -x, +x,
    /// -y, +y, -z, +z.
    pub lowest: FaceMinimums,
    /// The box around the corners inside the solid, and around the points where the surface
    /// crosses an edge between two corners. A crossing is where a straight line between the two
    /// corners' values passes zero. The box is in model units, and is `None` if no corner is
    /// inside.
    ///
    /// Only signs and zero crossings are used, so the box is right however steep the field is. A
    /// flat surface is placed exactly. A curved surface can bulge slightly past the crossings,
    /// and detail finer than a cell can lie unseen between corners.
    pub solid: Option<Aabb>,
    /// The box that contains every part of the solid, including parts that the corners do not
    /// show, as long as the field is no steeper than a distance. It surrounds everything within
    /// half a cell's diagonal of the corners that are that close to a surface. It is `None` if
    /// no corner is.
    pub near: Option<Aabb>,
}

impl CornerExtent {
    /// Whether a corner on face `face` is inside the solid, so that the solid reaches that face
    /// and is cut off there. Faces are in the order of [`FaceMinimums`].
    pub fn touches(&self, face: usize) -> bool {
        self.lowest[face] < 0.0
    }
}

/// Finds how far a pipeline's result reaches, so that its grid can be made to fit.
///
/// Steps can make a model larger, but the grid has to be chosen before they run. The app therefore
/// first takes a rough look on a very large grid, which only has the corners of its cells, and uses
/// this check on the result. Such a field comes from
/// [`StepRunner::corners_work`](crate::StepRunner::corners_work) or
/// [`Voxelizer::voxelize_corners`](crate::Voxelizer::voxelize_corners).
///
/// [`FaceCheck`](crate::FaceCheck) does the same for a field that has bricks, and is exact.
pub struct ExtentCheck(FieldPass);

impl ExtentCheck {
    /// Compiles the shader and builds its pass. Do this once.
    pub async fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        FieldPass::new(
            device,
            shaders::EXTENT,
            "distill extent",
            &["extent"],
            FOUND_WORDS,
        )
        .await
        .map(Self)
    }

    /// Records checking `field`. Read the answer from the [`ExtentProbe`] once the encoder is
    /// submitted.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        field: &SparseSdf,
    ) -> ExtentProbe {
        let groups = (sparse::cells(field.grid()) + 1).map(|n| n.div_ceil(WORKGROUP_SIZE));
        let readback = self.0.readback(device, 1);
        self.0
            .record(device, encoder, field, &[groups], &readback, 0);
        ExtentProbe(WordProbe::new(readback), *field.grid())
    }
}

/// The answer of an [`ExtentCheck`], while it is on its way from the GPU. See [Getting an answer
/// from the GPU](crate#getting-an-answer-from-the-gpu).
#[derive(Clone, Debug)]
pub struct ExtentProbe(WordProbe, SdfGrid);

impl ExtentProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        self.0.start();
    }

    /// The result if it has arrived. This does not wait.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<CornerExtent, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| report(&words, &self.1)))
    }

    /// Waits for the result. This is for tests and for tools that can block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<CornerExtent, ReadbackError> {
        self.0.wait(device).map(|words| report(&words, &self.1))
    }
}

/// Reads the words of `Found` in `extent.wesl`, for a field on `grid`.
fn report(words: &[u32], grid: &SdfGrid) -> CornerExtent {
    // Reads the point at word `at`, in model units. The words count voxels along each axis, and
    // are stored inverted if `flip` is set. A voxel's index is the position of its centre.
    let point = |at: usize, flip: u32| {
        let voxels = Vec3::from_array(std::array::from_fn(|axis| {
            from_key(words[at + axis] ^ flip)
        }));
        grid.min + (voxels + 0.5) * grid.voxel_size
    };
    // No point is further than this from the nearest corner of its cell.
    let half_diagonal = 0.5 * 3.0_f32.sqrt() * BRICK as f32 * grid.voxel_size;
    CornerExtent {
        lowest: std::array::from_fn(|face| from_key(!words[face])),
        solid: (words[9] != 0).then(|| Aabb::new(point(6, u32::MAX), point(9, 0))),
        near: (words[15] != 0).then(|| {
            Aabb::new(
                point(12, u32::MAX) - half_diagonal,
                point(15, 0) + half_diagonal,
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The field's bindings, including its grid, belong to `sparse_field`, and are checked with
    /// it.
    #[test]
    fn kernel_validates() {
        shaders::compile(shaders::EXTENT).unwrap_or_else(|e| panic!("{e}"));
    }
}
