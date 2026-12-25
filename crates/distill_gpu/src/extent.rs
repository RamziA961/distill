//! Where a field of corners alone reaches: a rough look at a pipeline's result over a large
//! grid, from its cells' corners, to fit the grid it runs on before running it there. See
//! [`crate::Voxelizer::voxelize_corners`] and [`crate::StepRunner::corners_work`].

use distill_core::{Aabb, BRICK, SdfGrid};
use glam::Vec3;

use crate::{
    FaceMinimums, ReadbackError, SparseSdf,
    faces::from_key,
    field_pass::FieldPass,
    readback::WordProbe,
    shaders::{self, ShaderError},
    sparse,
};

/// Must match `@workgroup_size` of `extent` in `extent.wesl`.
const WORKGROUP_SIZE: u32 = 4;
/// `Found` in `extent.wesl`: six face keys, then the lowest and highest points of the
/// solid's box and of the box near a surface, three words each.
const FOUND_WORDS: usize = 18;

/// Where a field reaches, from its cells' corners alone, as an [`ExtentCheck`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerExtent {
    /// The lowest corner value on each face of the grid, in model units, in the order -x,
    /// +x, -y, +y, -z, +z.
    pub lowest: FaceMinimums,
    /// The box of the corners inside and of where the surface crosses the edges between
    /// corners, the line between their values passing zero, in model units, or `None` if
    /// no corner is inside. From signs and where values cross zero, so it holds however
    /// steep the field. A flat surface is placed exactly; a curved one can bulge a little
    /// past the crossings, and detail finer than a cell can lie between corners unseen.
    pub solid: Option<Aabb>,
    /// The box anything of the solid lies in, seen by the corners or not, for a field no
    /// steeper than a distance: of all within half a cell's diagonal of the corners that
    /// close to a surface, or `None` if none is.
    pub near: Option<Aabb>,
}

impl CornerExtent {
    /// Whether a corner on face `face`, in [`FaceMinimums`] order, is inside: the solid
    /// reaches the face and is cut off there.
    pub fn touches(&self, face: usize) -> bool {
        self.lowest[face] < 0.0
    }
}

/// Finds where a field reaches from its cells' corners: see [`CornerExtent`].
pub struct ExtentCheck(FieldPass);

impl ExtentCheck {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        FieldPass::new(
            device,
            shaders::EXTENT,
            "distill extent",
            &["extent"],
            FOUND_WORDS,
        )
        .map(Self)
    }

    /// Records the pass finding where `field` reaches from its cells' corners. Once the
    /// encoder is submitted, [`ExtentProbe::start`] reads the result back.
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

/// An [`ExtentCheck`] on its way back from the GPU, with the grid it looked over. Call
/// [`Self::start`] once the encoder it was recorded into is submitted, then [`Self::poll`]
/// until it gives the result.
#[derive(Clone, Debug)]
pub struct ExtentProbe(WordProbe, SdfGrid);

impl ExtentProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        self.0.start();
    }

    /// The result once it is back, without waiting for it.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<CornerExtent, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| report(&words, &self.1)))
    }

    /// Waits for the result. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<CornerExtent, ReadbackError> {
        self.0.wait(device).map(|words| report(&words, &self.1))
    }
}

/// What `Found` in `extent.wesl` holds, as words, for a field on `grid`.
fn report(words: &[u32], grid: &SdfGrid) -> CornerExtent {
    // Voxels along each axis from word `at`, complemented first if `flip`, then the point
    // they are in model units: a voxel's centre is at its index.
    let point = |at: usize, flip: u32| {
        let voxels = Vec3::from_array(std::array::from_fn(|axis| {
            from_key(words[at + axis] ^ flip)
        }));
        grid.min + (voxels + 0.5) * grid.voxel_size
    };
    // No point is further from its cell's nearest corner.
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

    /// The field's bindings, its grid among them, are `sparse_field`'s, checked with it.
    #[test]
    fn kernel_validates() {
        shaders::compile(shaders::EXTENT).unwrap_or_else(|e| panic!("{e}"));
    }
}
