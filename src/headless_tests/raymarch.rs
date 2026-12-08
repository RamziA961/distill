//! The raymarcher, drawn into images and checked against the sphere it was voxelized from.
//!
//! Each test draws the voxelized sphere with the raymarcher and, as a reference, the source
//! mesh with the same material, transform and light, from the same relative viewpoint. The
//! raymarched image is checked three ways: its outline against the analytic sphere, its
//! depth with cubes just in front of and behind the surface, and its shading against the
//! reference.

use std::sync::{Arc, Mutex};

use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::tonemapping::Tonemapping,
    math::Affine3A,
    pbr::ExtendedMaterial,
    prelude::*,
    render::{
        render_resource::TextureFormat,
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
};

use super::{has_gpu, headless_app, spawn_sphere, update_until};
use crate::voxelization::{
    VoxelizationData, raymarch::RaymarchRenderTarget, raymarch_material::RaymarchMaterialExtension,
};

type RaymarchMaterial = ExtendedMaterial<StandardMaterial, RaymarchMaterialExtension>;

const RADIUS: f32 = 1.0;
const IMAGE_SIZE: u32 = 128;
const MIDDLE: (u32, u32) = (IMAGE_SIZE / 2, IMAGE_SIZE / 2);
/// A colour the green spheres cannot reflect, so even their unlit side stands out.
const CLEAR: Color = Color::srgb(0.0, 0.0, 1.0);
/// Bright enough to see the shading, dim enough not to saturate it.
const LIGHT_LUX: f32 = 2_000.0;
/// How far the raymarched shading may stray from the mesh's, in linear light where the lit
/// side of the sphere is about 0.9. On a Radeon GPU the error is at most 0.013 mean and 0.06
/// worst across the tests.
///
/// Known limit: the raymarcher takes normals from central differences of the trilinear
/// field, which are visibly faceted, and that is most of this error. Lower both limits once
/// it has smoother normals (tricubic sampling or analytic gradients).
const MEAN_SHADING_ERROR: f32 = 0.02;
const MAX_SHADING_ERROR: f32 = 0.08;
/// The source mesh and its camera, kept apart from the raymarched scene.
const REFERENCE_LAYER: RenderLayers = RenderLayers::layer(1);
/// Pixels where a probe cube is put just in front of and just behind the surface.
const FRONT_PROBE: (u32, u32) = (IMAGE_SIZE / 2 + IMAGE_SIZE / 8, IMAGE_SIZE / 2);
const BACK_PROBE: (u32, u32) = (IMAGE_SIZE / 2 - IMAGE_SIZE / 8, IMAGE_SIZE / 2);

/// Where the sphere is drawn and seen from.
struct Setup {
    /// The camera's position relative to the sphere's centre, in world space.
    camera_offset: Vec3,
    /// Vertical field of view; the images are square.
    fov: f32,
    rotation: Quat,
    scale: Vec3,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            camera_offset: 4.0 * RADIUS * Vec3::Z,
            fov: std::f32::consts::FRAC_PI_4,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }
}

/// A camera looking at the sphere, which sits at the origin of its own space.
struct View {
    camera: Transform,
    tan_half_fov: f32,
    world_from_local: Affine3A,
}

impl View {
    fn new(setup: &Setup, object: &Transform) -> Self {
        Self {
            camera: Transform::from_translation(object.translation + setup.camera_offset)
                .looking_at(object.translation, Vec3::Y),
            tan_half_fov: (setup.fov / 2.0).tan(),
            world_from_local: object.compute_affine(),
        }
    }

    /// A camera at this view, drawing into `image`.
    fn spawn_camera(&self, setup: &Setup, image: &Handle<Image>) -> impl Bundle {
        (
            Camera3d::default(),
            Projection::Perspective(PerspectiveProjection {
                fov: setup.fov,
                ..default()
            }),
            RenderTarget::Image(image.clone().into()),
            Tonemapping::None,
            self.camera,
        )
    }

    /// The unit direction of the ray through the middle of pixel `(x, y)`, in world space.
    /// Image rows run downward.
    fn ray(&self, x: u32, y: u32) -> Vec3 {
        let ndc = |i: u32| (i as f32 + 0.5) / IMAGE_SIZE as f32 * 2.0 - 1.0;
        let in_camera = Vec3::new(
            ndc(x) * self.tan_half_fov,
            -ndc(y) * self.tan_half_fov,
            -1.0,
        );
        (self.camera.rotation * in_camera).normalize()
    }

    /// The ray through `(x, y)` in the sphere's space: its origin and unit direction.
    fn local_ray(&self, x: u32, y: u32) -> (Vec3, Vec3) {
        let local_from_world = self.world_from_local.inverse();
        (
            local_from_world.transform_point3(self.camera.translation),
            local_from_world
                .transform_vector3(self.ray(x, y))
                .normalize(),
        )
    }

    /// How far the ray through `(x, y)` passes from the sphere's centre, in its own space.
    fn miss_distance(&self, x: u32, y: u32) -> f32 {
        let (origin, dir) = self.local_ray(x, y);
        let along = origin.dot(dir);
        (origin.length_squared() - along * along).max(0.0).sqrt()
    }

    /// Where the ray through `(x, y)` first meets the sphere, in world space. It must hit.
    fn hit(&self, x: u32, y: u32) -> Vec3 {
        let (origin, dir) = self.local_ray(x, y);
        let along = origin.dot(dir);
        let disc = along * along - origin.length_squared() + RADIUS * RADIUS;
        assert!(disc > 0.0, "pixel ({x}, {y}) misses the sphere");
        self.world_from_local
            .transform_point3(origin + dir * (-along - disc.sqrt()))
    }
}

/// What a test drew.
struct Rendered {
    view: View,
    /// Voxel size in the sphere's space.
    voxel: f32,
    raymarched: Image,
    reference: Image,
}

/// Voxelizes a sphere and draws it with the raymarcher and as a mesh, as `setup` says.
fn render(setup: &Setup) -> Rendered {
    let mut app = headless_app();
    app.insert_resource(ClearColor(CLEAR))
        .insert_resource(GlobalAmbientLight::NONE);
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, RADIUS);

    let mut target = None;
    update_until(&mut app, "the raymarch target", |world| {
        let mut targets = world.query::<(
            Entity,
            &RaymarchRenderTarget,
            &MeshMaterial3d<RaymarchMaterial>,
        )>();
        target = targets
            .iter(world)
            .find(|(_, t, _)| t.source_entity == sphere)
            .map(|(entity, _, material)| (entity, material.0.clone()));
        target.is_some()
    });
    let (target, raymarch_material) = target.unwrap();
    let grid = app.world().get::<VoxelizationData>(sphere).unwrap().grid;
    let world = app.world_mut();

    // Turn and stretch the raymarched sphere where the app put it, and the mesh likewise at
    // the origin. Each camera sees only its own sphere.
    let mut transform = world.get_mut::<Transform>(target).unwrap();
    transform.rotation = setup.rotation;
    transform.scale = setup.scale;
    let raymarched_object = *transform;
    let reference_object = Transform {
        translation: Vec3::ZERO,
        ..raymarched_object
    };
    let view = View::new(setup, &raymarched_object);
    let reference_view = View::new(setup, &reference_object);

    let raymarched = new_image(world);
    let reference = new_image(world);
    world.spawn((
        view.spawn_camera(setup, &raymarched),
        RenderLayers::layer(0),
    ));
    world.spawn((
        reference_view.spawn_camera(setup, &reference),
        REFERENCE_LAYER,
    ));

    let base = world
        .resource::<Assets<RaymarchMaterial>>()
        .get(&raymarch_material)
        .unwrap()
        .base
        .clone();
    let base = world.resource_mut::<Assets<StandardMaterial>>().add(base);
    world
        .entity_mut(sphere)
        .insert((MeshMaterial3d(base), reference_object, REFERENCE_LAYER));

    // Lit from the front, above and to the right of the default view, so the shading
    // depends on every component of the normals.
    world.spawn((
        DirectionalLight {
            illuminance: LIGHT_LUX,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.5, -0.5, -1.0), Vec3::Y),
        RenderLayers::from_layers(&[0, 1]),
    ));

    // The raymarcher writes the depth of the surface it finds. A cube a few voxels in front
    // of the surface shows; one a few voxels behind it is hidden. Offsets are scaled so
    // they span at least four voxels in the sphere's space.
    //
    // Known limit: the march stops up to half a voxel short of the surface, and the
    // trilinear field is off by a fraction of a voxel. Bring the probes closer to the
    // surface once hits are refined to the field's zero crossing.
    let probe_mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::from_length(2.0 * grid.voxel_size));
    let probe_material = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.0, 0.0),
            unlit: true,
            ..default()
        });
    let offset = 4.0 * grid.voxel_size * setup.scale.max_element();
    for ((x, y), side) in [(FRONT_PROBE, -1.0), (BACK_PROBE, 1.0)] {
        let position = view.hit(x, y) + view.ray(x, y) * side * offset;
        world.spawn((
            Mesh3d(probe_mesh.clone()),
            MeshMaterial3d(probe_material.clone()),
            Transform::from_translation(position),
        ));
    }

    // The first frames may not have every material ready; capture until they show.
    let (raymarched_slot, reference_slot) = (Slot::default(), Slot::default());
    let mut frames = None;
    update_until(&mut app, "both spheres and the probe", |world| {
        let raymarched_frame = raymarched_slot.lock().unwrap().take();
        let reference_frame = reference_slot.lock().unwrap().take();
        if let (Some(drawn), Some(mesh)) = (raymarched_frame, reference_frame)
            && is_drawn(&drawn, MIDDLE)
            && is_probe(&drawn, FRONT_PROBE)
            && is_drawn(&mesh, MIDDLE)
        {
            frames = Some((drawn, mesh));
            return true;
        }
        capture(world, &raymarched, &raymarched_slot);
        capture(world, &reference, &reference_slot);
        false
    });
    let (raymarched, reference) = frames.unwrap();
    Rendered {
        view,
        voxel: grid.voxel_size,
        raymarched,
        reference,
    }
}

fn new_image(world: &mut World) -> Handle<Image> {
    let mut image =
        Image::new_target_texture(IMAGE_SIZE, IMAGE_SIZE, TextureFormat::Rgba8UnormSrgb, None);
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    world.resource_mut::<Assets<Image>>().add(image)
}

type Slot = Arc<Mutex<Option<Image>>>;

/// Asks for a copy of `image` once this frame is drawn, delivered into `slot`.
fn capture(world: &mut World, image: &Handle<Image>, slot: &Slot) {
    let slot = slot.clone();
    world
        .spawn(Screenshot::image(image.clone()))
        .observe(move |event: On<ScreenshotCaptured>| {
            *slot.lock().unwrap() = Some(event.image.clone());
        });
}

fn color(image: &Image, (x, y): (u32, u32)) -> Srgba {
    image.get_color_at(x, y).unwrap().to_srgba()
}

fn is_drawn(image: &Image, pixel: (u32, u32)) -> bool {
    color(image, pixel) != CLEAR.to_srgba()
}

fn is_probe(image: &Image, pixel: (u32, u32)) -> bool {
    let c = color(image, pixel);
    c.red > 0.9 && c.green < 0.1 && c.blue < 0.1
}

/// Whether `(x, y)` is within a few pixels of a probe, whose edges blend into its
/// neighbours.
fn near_probe(x: u32, y: u32) -> bool {
    [FRONT_PROBE, BACK_PROBE]
        .iter()
        .any(|&(px, py)| x.abs_diff(px) <= 3 && y.abs_diff(py) <= 3)
}

/// The green channel in linear light, so it is proportional to the light reaching the eye.
fn linear_green(image: &Image, (x, y): (u32, u32)) -> f32 {
    image.get_color_at(x, y).unwrap().to_linear().green
}

fn pixels() -> impl Iterator<Item = (u32, u32)> {
    (0..IMAGE_SIZE).flat_map(|y| (0..IMAGE_SIZE).map(move |x| (x, y)))
}

/// Away from the probes, a pixel shows the sphere exactly when its ray meets it. Rays that
/// pass within a voxel and a half of the outline may go either way: the march stops half a
/// voxel short of the surface and the field between voxels is interpolated.
///
/// Known limit: the stopping distance is a raymarcher shortcut, not a property of the SDF.
/// Narrow this band once hits are refined to the field's zero crossing.
fn assert_outline(rendered: &Rendered) {
    let wrong: Vec<_> = pixels()
        .filter(|&(x, y)| {
            let miss = rendered.view.miss_distance(x, y);
            !near_probe(x, y)
                && (miss - RADIUS).abs() >= 1.5 * rendered.voxel
                && is_drawn(&rendered.raymarched, (x, y)) != (miss < RADIUS)
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "pixels on the wrong side of the outline: {wrong:?}"
    );
}

fn assert_depth(rendered: &Rendered) {
    assert!(
        is_probe(&rendered.raymarched, FRONT_PROBE),
        "the cube in front of the surface is hidden"
    );
    assert!(
        !is_probe(&rendered.raymarched, BACK_PROBE),
        "the cube behind the surface shows through"
    );
}

/// Shading follows the normals, so inside the outline each pixel must be about as bright
/// as the mesh drawn with its own smooth normals.
fn assert_shading(rendered: &Rendered) {
    let errors: Vec<_> = pixels()
        .filter(|&(x, y)| !near_probe(x, y) && rendered.view.miss_distance(x, y) < 0.9 * RADIUS)
        .map(|pixel| {
            let error = linear_green(&rendered.raymarched, pixel)
                - linear_green(&rendered.reference, pixel);
            (pixel, error.abs())
        })
        .collect();
    let mean = errors.iter().map(|e| e.1).sum::<f32>() / errors.len() as f32;
    let (worst_pixel, worst) = errors
        .iter()
        .copied()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(
        mean < MEAN_SHADING_ERROR && worst < MAX_SHADING_ERROR,
        "shading differs from the mesh's: mean {mean}, worst {worst} at {worst_pixel:?}"
    );
}

fn assert_drawn_like_the_mesh(setup: &Setup) {
    let rendered = render(setup);
    assert_outline(&rendered);
    assert_depth(&rendered);
    assert_shading(&rendered);
}

#[test]
fn draws_the_sdf_from_outside() {
    if !has_gpu() {
        return;
    }
    assert_drawn_like_the_mesh(&Setup::default());
}

/// The raymarcher draws the box's far side, so it also works with the camera inside the
/// box. Near a corner the camera is inside the box but outside the sphere.
#[test]
fn draws_the_sdf_from_inside_its_box() {
    if !has_gpu() {
        return;
    }
    let setup = Setup {
        camera_offset: Vec3::splat(0.9 * RADIUS),
        fov: 100f32.to_radians(),
        ..default()
    };
    // The app's grid has a margin of a few voxels, so its box reaches past 1.03 radii.
    assert!(setup.camera_offset.max_element() < 1.03 * RADIUS);
    assert!(setup.camera_offset.length() > RADIUS);
    assert_drawn_like_the_mesh(&setup);
}

/// A turned and unevenly stretched target: the raymarcher must follow its matrices as they
/// update, and turn its normals with the inverse transpose.
#[test]
fn draws_a_turned_and_stretched_sdf() {
    if !has_gpu() {
        return;
    }
    assert_drawn_like_the_mesh(&Setup {
        camera_offset: 5.0 * RADIUS * Vec3::Z,
        rotation: Quat::from_euler(EulerRot::XYZ, 0.3, 0.5, 0.2),
        scale: Vec3::new(1.0, 1.4, 0.7),
        ..default()
    });
}
