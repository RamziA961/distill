use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Face, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};

use distill_core::SdfGrid;

use super::field_binding::{FieldBinding, field_material};
use crate::gpu_types::GpuSdfGrid;

/// Draws an SDF by sphere tracing it inside the cuboid the material is put on.
#[derive(Asset, Clone, Debug, TypePath)]
pub struct RaymarchMaterialExtension {
    /// The sparse field it draws, bound as `distill::sparse_field`.
    pub field: FieldBinding,

    /// Where the field sits in the entity's local space.
    pub grid: GpuSdfGrid,

    pub local_from_world: Mat4,

    pub world_from_local: Mat4,

    /// What the raymarcher draws: a [`PreviewView`] as the shader numbers it.
    pub view: u32,

    /// The section plane, from [`SectionView`].
    pub section: GpuSection,

    /// The thickness under which the thin-wall view marks a wall, from [`ThinWalls`], in
    /// the grid's units.
    pub thin_wall: f32,

    /// How much steeper than a distance the field is, from [`crate::SdfData`], as
    /// [`march_steepness`] keeps it: the marches divide each step by it.
    pub steepness: f32,
}

/// The raymarcher's bindings other than its field's.
#[derive(AsBindGroup)]
#[doc(hidden)]
pub struct RaymarchValues {
    #[uniform(102)]
    grid: GpuSdfGrid,
    #[uniform(103)]
    local_from_world: Mat4,
    #[uniform(104)]
    world_from_local: Mat4,
    #[uniform(105)]
    view: u32,
    #[uniform(106)]
    section: GpuSection,
    #[uniform(107)]
    thin_wall: f32,
    #[uniform(108)]
    steepness: f32,
}

impl RaymarchMaterialExtension {
    fn values(&self) -> RaymarchValues {
        RaymarchValues {
            grid: self.grid,
            local_from_world: self.local_from_world,
            world_from_local: self.world_from_local,
            view: self.view,
            section: self.section,
            thin_wall: self.thin_wall,
            steepness: self.steepness,
        }
    }
}

field_material!(RaymarchMaterialExtension, values: RaymarchValues);

/// The most the marches slow down for a steep field. A field steeper than this, such as one
/// a script cut with a jump, is still marched this carefully, with the shortest step
/// keeping the march from stalling, and can show holes.
pub const MAX_MARCH_STEEPNESS: f32 = 8.0;

/// What the marches divide each step by for a field `measured` times as steep as a
/// distance: at least 1, as a distance is marched as it is, and at most
/// [`MAX_MARCH_STEEPNESS`].
pub fn march_steepness(measured: f32) -> f32 {
    if measured.is_nan() {
        return 1.0;
    }
    measured.clamp(1.0, MAX_MARCH_STEEPNESS)
}

/// What the raymarched preview shows. One setting for every preview.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewView {
    /// The surface, lit like the mesh.
    #[default]
    Shaded,
    /// Every ray through the grid, coloured by how many times it sampled the field: blue for
    /// none, through green, to red at [`STEP_COUNT_SCALE`] or more. Misses are drawn too.
    StepCount,
    /// The surface, lit, with walls thinner than [`ThinWalls::threshold`] marked: red where
    /// thinnest, through orange to yellow near the threshold. A wall's thickness is how far
    /// it reaches straight in from the surface, along the surface's normal.
    ThinWalls,
    /// An x-ray of the field's sign: every ray through the grid shaded by how much of it is
    /// inside the solid, from dark blue for a little to white past [`SIGN_SCALE_VOXELS`]
    /// voxels, so cavities, walls and stray specks show without a section. Rays that meet
    /// the inside where they enter or leave the grid are red: the grid has a margin, so
    /// the field should be outside there, and inside is a sign error. Rays wholly outside
    /// are not drawn.
    Sign,
}

/// The thickness under which [`PreviewView::ThinWalls`] marks a wall, in model units: a
/// printer's thinnest wall. It is set to [`THIN_WALL_DEFAULT_VOXELS`] voxels when a model
/// opens, as models come in any units.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct ThinWalls {
    /// `None` until a model has opened.
    pub threshold: Option<f32>,
}

/// The thin-wall threshold a model opens with, in its grid's voxels.
pub const THIN_WALL_DEFAULT_VOXELS: f32 = 4.0;

/// Samples of the field at which the step-count view is fully red.
pub const STEP_COUNT_SCALE: u32 = 128;

/// The length inside the solid, in voxels, at which the sign view is two thirds of the way
/// from [`SIGN_THIN_COLOR`] to [`SIGN_THICK_COLOR`]: light falls off through the solid as
/// through tinted glass, so a wall a few voxels thick shows faintly and a solid part
/// brightly.
pub const SIGN_SCALE_VOXELS: f32 = 16.0;
/// The sign view's colour where a ray is barely inside, in linear light. Kept in step with
/// `raymarch::views`.
pub const SIGN_THIN_COLOR: [f32; 3] = [0.02, 0.06, 0.25];
/// The sign view's colour where a ray is long inside, in linear light.
pub const SIGN_THICK_COLOR: [f32; 3] = [0.85, 0.95, 1.0];
/// The sign view's colour where a ray meets the inside at the grid's edge, in linear light.
pub const SIGN_EDGE_COLOR: [f32; 3] = [1.0, 0.1, 0.05];

/// A plane through every preview's grid. The part of the model on one side of it is cut
/// away, and the plane shows the field where it crosses the grid: blue inside, orange
/// outside, darker away from the surface, with a line every [`SECTION_CONTOUR_VOXELS`] voxels
/// of distance and a white line on the surface. One setting for every preview.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SectionView {
    pub enabled: bool,
    /// The way the plane faces, in the model's own space: a unit vector, along an axis or
    /// tilted any way.
    pub direction: Vec3,
    /// Cuts away the side `direction` points to, or the other side when set.
    pub flipped: bool,
    /// Where the plane crosses the grid along `direction`, from 0 where the plane first
    /// touches the grid to 1 where it last does. Along an axis, 0 is the grid's low side
    /// and 1 its high side.
    pub position: f32,
}

impl Default for SectionView {
    fn default() -> Self {
        Self {
            enabled: false,
            direction: Vec3::X,
            flipped: false,
            position: 0.5,
        }
    }
}

/// An axis of the model's own space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SectionAxis {
    #[default]
    X,
    Y,
    Z,
}

impl SectionView {
    /// The unit normal of the plane that points to the side cut away, in the model's space.
    pub fn cut_normal(&self) -> Vec3 {
        if self.flipped {
            -self.direction
        } else {
            self.direction
        }
    }

    /// The axis the plane is square to, if it is not tilted.
    pub fn axis(&self) -> Option<SectionAxis> {
        [SectionAxis::X, SectionAxis::Y, SectionAxis::Z]
            .into_iter()
            .find(|axis| self.direction.abs_diff_eq(axis.unit(), 1e-6))
    }

    /// A point on the plane, in the grid's space: the nearest to the grid's centre.
    pub fn point(&self, grid: &SdfGrid) -> Vec3 {
        let centre = grid.bounds().center();
        centre
            + self.direction
                * (self.position.clamp(0.0, 1.0) - 0.5)
                * extent(self.direction, grid.extent())
    }

    /// The position that puts the plane through `point`, in the grid's space, as it faces
    /// now; clamped to the grid.
    pub fn position_through(&self, grid: &SdfGrid, point: Vec3) -> f32 {
        let centre = grid.bounds().center();
        let across = extent(self.direction, grid.extent());
        (0.5 + (point - centre).dot(self.direction) / across).clamp(0.0, 1.0)
    }
}

/// How far a plane facing the unit vector `direction` travels across a grid of size `size`,
/// from first touching it to last.
fn extent(direction: Vec3, size: Vec3) -> f32 {
    direction.abs().dot(size)
}

impl SectionAxis {
    /// The unit vector along this axis.
    pub fn unit(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }
}

/// Distance between the lines drawn on the section plane, in voxels.
pub const SECTION_CONTOUR_VOXELS: u32 = 8;

/// The section plane's colour inside the solid at the surface, in linear light. It darkens
/// away from the surface.
pub const SECTION_INSIDE_COLOR: [f32; 3] = [0.10, 0.30, 0.90];

/// The section plane's colour outside the solid at the surface, in linear light.
pub const SECTION_OUTSIDE_COLOR: [f32; 3] = [0.95, 0.45, 0.10];

/// [`SectionView`] as the raymarcher reads it. The shader finds the plane in each
/// preview's grid as [`SectionView::point`] does.
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct GpuSection {
    /// The way the plane faces.
    direction: Vec3,
    /// 1 when the section is shown.
    enabled: u32,
    position: f32,
    /// 1 when the side `direction` points away from is cut away.
    flipped: u32,
}

impl From<SectionView> for GpuSection {
    fn from(section: SectionView) -> Self {
        Self {
            direction: section.direction,
            enabled: section.enabled.into(),
            position: section.position.clamp(0.0, 1.0),
            flipped: section.flipped.into(),
        }
    }
}

impl PreviewView {
    /// The number the shader knows the view by.
    pub(crate) fn shader_value(self) -> u32 {
        match self {
            Self::Shaded => 0,
            Self::StepCount => 1,
            Self::ThinWalls => 2,
            Self::Sign => 3,
        }
    }
}

impl MaterialExtension for RaymarchMaterialExtension {
    fn fragment_shader() -> ShaderRef {
        "embedded://distill_bevy/shaders/raymarcher.frag.wesl".into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Shade the far side of the cuboid so the camera can also be inside it.
        descriptor.primitive.cull_mode = Some(Face::Front);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> SdfGrid {
        SdfGrid {
            min: Vec3::new(-1.0, -2.0, -3.0),
            voxel_size: 0.5,
            resolution: UVec3::new(8, 6, 10),
        }
    }

    fn facing(direction: Vec3, position: f32) -> SectionView {
        SectionView {
            enabled: true,
            direction,
            flipped: false,
            position,
        }
    }

    #[test]
    fn along_an_axis_the_position_runs_from_the_low_side_to_the_high() {
        let grid = grid();
        assert_eq!(facing(Vec3::Y, 0.0).point(&grid).y, grid.min.y);
        assert_eq!(
            facing(Vec3::Y, 0.25).point(&grid).y,
            grid.min.y + 0.25 * grid.extent().y
        );
        assert_eq!(
            facing(Vec3::Y, 1.0).point(&grid).y,
            grid.min.y + grid.extent().y
        );
    }

    #[test]
    fn a_tilted_plane_touches_the_grid_at_its_ends() {
        let grid = grid();
        let direction = Vec3::ONE.normalize();
        // At 0 the plane touches the grid's lowest corner, at 1 its highest.
        let low = facing(direction, 0.0).point(&grid);
        let high = facing(direction, 1.0).point(&grid);
        let far = grid.bounds().max;
        assert!((low - grid.min).dot(direction).abs() < 1e-5);
        assert!((high - far).dot(direction).abs() < 1e-5);
    }

    #[test]
    fn the_position_through_a_point_puts_the_plane_through_it() {
        let grid = grid();
        let section = facing(Vec3::new(1.0, 2.0, 0.5).normalize(), 0.0);
        let point = Vec3::new(0.5, -0.5, -1.0);
        let through = SectionView {
            position: section.position_through(&grid, point),
            ..section
        };
        assert!((through.point(&grid) - point).dot(section.direction).abs() < 1e-5);
    }

    #[test]
    fn only_an_untilted_plane_has_an_axis() {
        assert_eq!(facing(Vec3::Z, 0.5).axis(), Some(SectionAxis::Z));
        assert_eq!(facing(Vec3::ONE.normalize(), 0.5).axis(), None);
    }
}
