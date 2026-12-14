//! Binding a sparse field in a material's group, as `distill::sparse_field` in
//! `shaders/sparse_field.wesl` declares it. Bevy's `AsBindGroup` derive binds only images
//! and values; a material holding a field derives its other bindings on a struct of their
//! own, made from it by a method, and implements `AsBindGroup` with [`field_material!`],
//! which adds the field's.

use std::sync::Arc;

use bevy::render::render_resource::{
    BindGroupLayoutEntry, BindingType, BufferBindingType, SamplerBindingType, ShaderStages,
    TextureSampleType, TextureViewDimension, UnpreparedBindingResource,
};
use distill_gpu::SparseSdf;

/// The bindings `shaders/sparse_field.wesl` gives the field, besides the grid, which the
/// material binds as a value: the pool, its sampler, the coarse grid, the table and the
/// counter, whose flags say whether the field is whole.
const POOL: u32 = 100;
const SAMPLER: u32 = 101;
const COARSE: u32 = 109;
const TABLE: u32 = 110;
const COUNTER: u32 = 111;

/// The field a material draws, or none until a run has made one. Two are the same if they
/// are the same field on the GPU.
#[derive(Clone, Debug, Default)]
pub struct FieldBinding(pub Option<Arc<SparseSdf>>);

impl PartialEq for FieldBinding {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl FieldBinding {
    /// The layout's entries for the field, seen by fragment shaders.
    pub(crate) fn layout_entries() -> [BindGroupLayoutEntry; 5] {
        let entry = |binding, ty| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let storage = |binding| {
            entry(
                binding,
                BindingType::Buffer {
                    ty: BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        [
            entry(
                POOL,
                BindingType::Texture {
                    sample_type: TextureSampleType::Float { filterable: true },
                    view_dimension: TextureViewDimension::D3,
                    multisampled: false,
                },
            ),
            entry(SAMPLER, BindingType::Sampler(SamplerBindingType::Filtering)),
            storage(COARSE),
            storage(TABLE),
            storage(COUNTER),
        ]
    }

    /// The field's resources, by binding, or `None` before there is a field.
    pub(crate) fn resources(&self) -> Option<[(u32, UnpreparedBindingResource); 5]> {
        let field = self.0.as_ref()?;
        Some([
            (
                POOL,
                UnpreparedBindingResource::TextureView(
                    TextureViewDimension::D3,
                    field.pool_view().clone().into(),
                ),
            ),
            (
                SAMPLER,
                UnpreparedBindingResource::Sampler(
                    SamplerBindingType::Filtering,
                    field.sampler().clone().into(),
                ),
            ),
            (
                COARSE,
                UnpreparedBindingResource::Buffer(field.coarse().clone().into()),
            ),
            (
                TABLE,
                UnpreparedBindingResource::Buffer(field.table().clone().into()),
            ),
            (
                COUNTER,
                UnpreparedBindingResource::Buffer(field.counter().clone().into()),
            ),
        ])
    }
}

/// Implements `AsBindGroup` for `$material`, whose `$values` method makes the struct,
/// `$values_type`, deriving its bindings other than the field, and whose `field` is a
/// [`FieldBinding`]. Before it has a field, its bind group waits, and it is not drawn.
macro_rules! field_material {
    ($material:ty, $values:ident: $values_type:ty) => {
        impl bevy::render::render_resource::AsBindGroup for $material {
            type Data = <$values_type as bevy::render::render_resource::AsBindGroup>::Data;
            type Param = <$values_type as bevy::render::render_resource::AsBindGroup>::Param;

            fn label() -> &'static str {
                stringify!($material)
            }

            fn bind_group_data(&self) -> Self::Data {
                self.$values().bind_group_data()
            }

            fn build_bind_group(
                &self,
                layout: &bevy::render::render_resource::BindGroupLayout,
                render_device: &bevy::render::renderer::RenderDevice,
                param: &mut bevy::ecs::system::SystemParamItem<'_, '_, Self::Param>,
                force_no_bindless: bool,
                output: &mut bevy::render::render_resource::BindGroupBuilder,
            ) -> Result<(), bevy::render::render_resource::AsBindGroupError> {
                let resources = self
                    .field
                    .resources()
                    .ok_or(bevy::render::render_resource::AsBindGroupError::RetryNextUpdate)?;
                self.$values().build_bind_group(
                    layout,
                    render_device,
                    param,
                    force_no_bindless,
                    output,
                )?;
                output.binding_resources.extend(resources);
                Ok(())
            }

            fn bind_group_layout_entries(
                render_device: &bevy::render::renderer::RenderDevice,
                force_no_bindless: bool,
            ) -> Vec<bevy::render::render_resource::BindGroupLayoutEntry> {
                let mut entries =
                    <$values_type>::bind_group_layout_entries(render_device, force_no_bindless);
                entries.extend($crate::preview::field_binding::FieldBinding::layout_entries());
                entries
            }
        }
    };
}

pub(crate) use field_material;
