//! The raymarched preview. Each entity's SDF is drawn where its mesh is, by sphere tracing it
//! inside a box around its grid.

use bevy::{asset::embedded_asset, pbr::ExtendedMaterial, prelude::*};
use distill_script::shaders::{LIBRARY, PACKAGE, ShaderFile};

mod field_binding;
pub(crate) mod gpu_types;
mod raymarch;
mod raymarch_material;
mod section;
mod section_plane;
mod view;

pub use field_binding::FieldBinding;
pub use raymarch::{GridOutline, RaymarchRenderTarget};
pub use raymarch_material::{MAX_MARCH_STEEPNESS, RaymarchMaterialExtension, march_steepness};
pub use section::{
    SECTION_CONTOUR_VOXELS, SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR, SectionAxis, SectionView,
};
pub use section_plane::{SectionPlane, SectionPlaneMaterial};
pub use view::{
    PreviewView, SIGN_EDGE_COLOR, SIGN_SCALE_VOXELS, SIGN_THICK_COLOR, SIGN_THIN_COLOR,
    STEP_COUNT_SCALE, SurfaceColor, THIN_WALL_DEFAULT_VOXELS, ThinWalls,
};

/// The material that draws an SDF by raymarching it.
pub type RaymarchMaterial = ExtendedMaterial<StandardMaterial, RaymarchMaterialExtension>;

/// Makes every preview follow its model and the view, except where it is drawn, which is set once the
/// transforms are known. It runs in `Update`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreviewSystems;

/// Draws every computed [`crate::SdfData`] with the raymarcher.
pub struct PreviewPlugin;

impl Plugin for PreviewPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library(app);
        embedded_asset!(app, "shaders/raymarcher.frag.wesl");
        embedded_asset!(app, "shaders/section_plane.frag.wesl");
        app.add_plugins((
            MaterialPlugin::<RaymarchMaterial>::default(),
            MaterialPlugin::<SectionPlaneMaterial>::default(),
        ))
        .init_resource::<PreviewView>()
        .init_resource::<SurfaceColor>()
        .init_resource::<ThinWalls>()
        .init_resource::<SectionView>();

        app.add_systems(
            Update,
            (
                // The plane is spawned in the same frame as its preview, so that it follows when
                // the preview first moves into place.
                (
                    raymarch::spawn_raymarch_render_targets,
                    section_plane::spawn_section_planes,
                )
                    .chain(),
                (
                    raymarch::update_raymarch_textures,
                    raymarch::update_grid_outlines,
                )
                    .chain(),
                section_plane::update_section_plane_textures,
                raymarch::reset_thin_walls,
                raymarch::update_raymarch_settings.run_if(
                    |view: Res<PreviewView>, section: Res<SectionView>, thin: Res<ThinWalls>| {
                        view.is_changed() || section.is_changed() || thin.is_changed()
                    },
                ),
                section_plane::update_section_planes.run_if(resource_changed::<SectionView>),
            )
                .in_set(PreviewSystems),
        );
        app.add_systems(
            PostUpdate,
            (
                raymarch::update_raymarch_transforms,
                section_plane::update_section_plane_transforms,
            )
                .after(TransformSystems::Propagate),
        );
    }
}

/// `distill::sparse_field`, with its bindings in a material's bind group.
const SPARSE_FIELD: ShaderFile = ShaderFile {
    name: "sparse_field",
    source: include_str!("shaders/sparse_field.wesl"),
};

/// The name and source of each of the raymarcher's own modules, which it imports as
/// `distill_bevy::raymarch::<name>`.
const RAYMARCH_MODULES: [(&str, &str); 5] = [
    ("field", include_str!("shaders/raymarch/field.wesl")),
    ("march", include_str!("shaders/raymarch/march.wesl")),
    ("ray", include_str!("shaders/raymarch/ray.wesl")),
    ("section", include_str!("shaders/raymarch/section.wesl")),
    ("views", include_str!("shaders/raymarch/views.wesl")),
];

/// Keeps shader modules loaded, so that imports of them can be resolved. These are distill_script's
/// shared WESL modules, for `import distill::...` in the raymarcher and in any other shader that
/// the app loads, and the raymarcher's own modules, for `import distill_bevy::raymarch::...`.
/// The module `distill::sparse_field` is the app's own version, which binds the sparse field in
/// a material's bind group.
#[derive(Resource)]
struct ShaderLibrary(#[allow(dead_code)] Vec<Handle<Shader>>);

/// The path that Bevy has to load `file` from, so that shaders can import it as `distill::<name>`.
fn library_path(file: &ShaderFile) -> String {
    format!("embedded://{PACKAGE}/{}.wesl", file.name)
}

fn load_shader_library(app: &mut App) {
    let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
    let library = LIBRARY
        .iter()
        .filter(|file| file.name != SPARSE_FIELD.name)
        .map(|file| Shader::from_wesl(file.source, library_path(file)))
        .chain([Shader::from_wesl(
            SPARSE_FIELD.source,
            library_path(&SPARSE_FIELD),
        )]);
    let raymarch = RAYMARCH_MODULES.iter().map(|(name, source)| {
        Shader::from_wesl(
            *source,
            format!("embedded://distill_bevy/raymarch/{name}.wesl"),
        )
    });
    let handles = library
        .chain(raymarch)
        .map(|shader| shaders.add(shader))
        .collect();
    app.insert_resource(ShaderLibrary(handles));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app's `sparse_field` replaces a module of distill_script's library. If the library
    /// renamed that module, both would be loaded, which this test catches.
    #[test]
    fn the_apps_sparse_field_replaces_the_librarys() {
        let replaced = LIBRARY
            .iter()
            .filter(|file| file.name == SPARSE_FIELD.name)
            .count();
        assert_eq!(replaced, 1);
    }
}
