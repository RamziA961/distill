//! Binds a sparse field in a material's bind group, as `distill::sparse_field` in
//! `shaders/sparse_field.wesl` declares it.
//!
//! Bevy's `AsBindGroup` derive can only bind images and values. A material with a field
//! therefore has a separate struct for its other bindings, which derives them. The material has
//! a method that makes this struct, and implements `AsBindGroup` with [`field_material!`], which
//! adds the field's bindings.

use std::sync::Arc;

use bevy::render::render_resource::{
    BindGroupLayoutEntry, BindingType, BufferBindingType, SamplerBindingType, ShaderStages,
    TextureSampleType, TextureViewDimension, UnpreparedBindingResource,
};
use distill_gpu::SparseSdf;

/// The binding numbers of the field in `shaders/sparse_field.wesl`: its pool, the pool's
/// sampler, the coarse grid, the table, and the counter, whose flags say whether the field is
/// whole. The grid is not included, because the material binds it as a value.
const POOL: u32 = 100;
const SAMPLER: u32 = 101;
const COARSE: u32 = 109;
const TABLE: u32 = 110;
const COUNTER: u32 = 111;

/// The field that a material draws, or `None` until a run has made one. Two of these are equal
/// if they are the same field on the GPU.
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
    /// The field's entries in the bind group's layout. Only fragment shaders use them.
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

    /// The field's resources with their binding numbers, or `None` if there is no field yet.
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

/// Implements `AsBindGroup` for `$material`. Its method `$values` must return a `$values_type`,
/// a struct that derives all bindings except the field's. Its `field` must be a
/// [`FieldBinding`]. Until there is a field, the bind group is not ready and the material is not
/// drawn.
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
