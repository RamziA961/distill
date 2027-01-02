//! Shows the model while its mesh or solid is being made, so that the view is not empty.
//!
//! This is a copy of the field's preview that always draws the plain model. The preview itself may be
//! cut by a section, or coloured by thickness, and the tools and legends for that are only there in the
//! mode for the field. It stays as it is, because an agent can ask for a picture of it at any time.

use bevy::{light::NotShadowCaster, prelude::*};
use distill_bevy::{RaymarchMaterial, RaymarchRenderTarget};

use super::{ExportedView, Progress};
use crate::view::mode::{Mode, ShownIn};

/// Marks the copy.
#[derive(Component)]
pub(super) struct StandIn;

/// What draws the field.
type Preview = (
    &'static ChildOf,
    &'static Mesh3d,
    &'static MeshMaterial3d<RaymarchMaterial>,
);

/// The copy of it, and the mode that shows that.
type Copied = (
    Entity,
    &'static mut ShownIn,
    &'static mut Mesh3d,
    &'static MeshMaterial3d<RaymarchMaterial>,
);

/// Adds the copy when the work starts, keeps it up to date with the preview, and removes it once the
/// work is done.
pub(super) fn update(
    mut commands: Commands,
    mode: Res<Mode>,
    view: Res<ExportedView>,
    previews: Query<Preview, (With<RaymarchRenderTarget>, Without<StandIn>)>,
    mut copies: Query<Copied, With<StandIn>>,
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    mut changes: MessageReader<AssetEvent<RaymarchMaterial>>,
) {
    let is_needed = *mode == view.what.mode() && matches!(view.progress(), Progress::Making);
    let Some((model, mesh, material)) = previews.iter().next().filter(|_| is_needed) else {
        changes.clear();
        for (copy, ..) in &mut copies {
            commands.entity(copy).despawn();
        }
        return;
    };
    let has_changed = (changes.read()).any(|change| change.is_modified(material));
    let Some(plain) = materials.get(material).map(plain) else {
        return;
    };
    if let Some((_, mut shown_in, mut copied_mesh, copied_material)) = copies.iter_mut().next() {
        // The user can go from one mode straight to the other.
        shown_in.0 = *mode;
        copied_mesh.set_if_neq(mesh.clone());
        if has_changed && let Some(mut copied) = materials.get_mut(copied_material) {
            *copied = plain;
        }
        return;
    }
    commands.spawn((
        ChildOf(model.parent()),
        StandIn,
        ShownIn(*mode),
        mesh.clone(),
        MeshMaterial3d(materials.add(plain)),
        NotShadowCaster,
    ));
}

/// The same as `material`, without the section or another view.
fn plain(material: &RaymarchMaterial) -> RaymarchMaterial {
    RaymarchMaterial {
        base: material.base.clone(),
        extension: material.extension.plain(),
    }
}
