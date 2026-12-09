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
    prelude::*,
    render::{
        render_resource::TextureFormat,
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
};

use super::{has_gpu, headless_app, spawn_sphere, update_until};
use distill_bevy::{
    BvhTargetMarker, PreviewView, RaymarchMaterial, RaymarchRenderTarget, STEP_COUNT_SCALE,
    SdfData, VoxelizeTargetMarker,
};

const RADIUS: f32 = 1.0;
const IMAGE_SIZE: u32 = 128;
const MIDDLE: (u32, u32) = (IMAGE_SIZE / 2, IMAGE_SIZE / 2);
/// A colour the green spheres cannot reflect, so even their unlit side stands out.
const CLEAR: Color = Color::srgb(0.0, 0.0, 1.0);
/// Bright enough to see the shading, dim enough not to saturate it.
const LIGHT_LUX: f32 = 2_000.0;
/// How far the raymarched shading may stray from the mesh's, in linear light where the lit
/// side of the sphere is about 0.9. On a Radeon GPU the error is at most 0.008 mean and
/// 0.032 worst across the tests. Much of what is left comes from the source mesh: the field
/// is the distance to its flat facets, where the reference shades with smooth normals.
const MEAN_SHADING_ERROR: f32 = 0.01;
const MAX_SHADING_ERROR: f32 = 0.04;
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
    view: PreviewView,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            camera_offset: 4.0 * RADIUS * Vec3::Z,
            fov: std::f32::consts::FRAC_PI_4,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            view: PreviewView::Shaded,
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
        .insert_resource(GlobalAmbientLight::NONE)
        .insert_resource(setup.view);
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
    let grid = app.world().get::<SdfData>(sphere).unwrap().grid;
    let world = app.world_mut();

    // Turn and stretch the mesh at the origin, as the app places a model. The raymarched
    // sphere is its child, beside it, so it turns and stretches with it: its place in the
    // world is the mesh's transform applied to its own. Each camera sees only its own sphere.
    let reference_object = Transform {
        rotation: setup.rotation,
        scale: setup.scale,
        ..default()
    };
    let raymarched_object =
        reference_object.mul_transform(*world.get::<Transform>(target).unwrap());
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

    // The raymarcher writes the depth of the surface it finds. A cube whose near face is
    // half a voxel in front of the surface shows; one whose near face is half a voxel
    // behind it is hidden. Offsets are scaled so they span at least that in the sphere's
    // space.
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
    let offset = 1.5 * grid.voxel_size * setup.scale.max_element();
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
/// pass within half a voxel of the outline may go either way, as the field between voxels
/// is interpolated.
fn assert_outline(rendered: &Rendered) {
    let wrong: Vec<_> = pixels()
        .filter(|&(x, y)| {
            let miss = rendered.view.miss_distance(x, y);
            !near_probe(x, y)
                && (miss - RADIUS).abs() >= 0.5 * rendered.voxel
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
    // The plugin's grid has a margin of a few voxels, so its box reaches past 1.03 radii.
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

/// Whether the ray from `origin` along `dir` passes through the box centred on the origin
/// with half extents `half`.
fn ray_meets_box(origin: Vec3, dir: Vec3, half: Vec3) -> bool {
    let inverse = dir.recip();
    let a = (-half - origin) * inverse;
    let b = (half - origin) * inverse;
    let near = a.min(b).max_element();
    let far = a.max(b).min_element();
    near <= far && far > 0.0
}

/// A slab two voxels thick, seen nearly edge-on. Sphere tracing that steps the whole value
/// of the interpolated field can cross it between two samples, leaving holes.
#[test]
fn draws_a_thin_slab_at_a_grazing_angle() {
    if !has_gpu() {
        return;
    }
    // About 1° above the slab's plane.
    assert_slab_drawn(0.02, 1.5..3.0, Vec3::new(0.0, 0.05, 3.0));
}

/// Draws a slab `2 * half_y` thick, which must be `thickness` voxels, seen from
/// `camera_offset`, and checks it has no holes and is not drawn far past its faces.
fn assert_slab_drawn(half_y: f32, thickness: std::ops::Range<f32>, camera_offset: Vec3) {
    let half = Vec3::new(1.0, half_y, 1.0);
    let mut app = headless_app();
    app.insert_resource(ClearColor(CLEAR));
    let world = app.world_mut();
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::from_size(2.0 * half));
    // The source mesh is drawn only for cameras that look at its layer, which none does.
    let slab = world
        .spawn((
            VoxelizeTargetMarker,
            BvhTargetMarker,
            Mesh3d(mesh),
            REFERENCE_LAYER,
        ))
        .id();

    let mut target = None;
    update_until(&mut app, "the raymarch target", |world| {
        let mut targets = world.query::<(Entity, &RaymarchRenderTarget)>();
        target = targets
            .iter(world)
            .find(|(_, t)| t.source_entity == slab)
            .map(|(entity, _)| entity);
        target.is_some()
    });
    let world = app.world_mut();
    let voxel = world.get::<SdfData>(slab).unwrap().grid.voxel_size;
    let voxels = 2.0 * half.y / voxel;
    assert!(
        thickness.contains(&voxels),
        "the slab should be {thickness:?} voxels thick, not {voxels}"
    );

    // Looking at the slab's middle.
    let setup = Setup {
        camera_offset,
        fov: 30f32.to_radians(),
        ..default()
    };
    let object = *world.get::<Transform>(target.unwrap()).unwrap();
    let view = View::new(&setup, &object);
    let image = new_image(world);
    world.spawn(view.spawn_camera(&setup, &image));

    // The first frames may not have the material ready. Take the first frame that shows
    // the slab, or the last of a few, so a slab never drawn fails as holes.
    let slot = Slot::default();
    let mut drawn = None;
    let mut frames = 0;
    update_until(&mut app, "a frame of the slab", |world| {
        if let Some(frame) = slot.lock().unwrap().take() {
            frames += 1;
            if is_drawn(&frame, MIDDLE) || frames == 30 {
                drawn = Some(frame);
                return true;
            }
        }
        capture(world, &image, &slot);
        false
    });
    let drawn = drawn.unwrap();

    // Rays that pass inside the slab must show it, and rays that pass clear of it must not;
    // within a quarter of a voxel of its faces either may happen.
    let margin = Vec3::splat(0.25 * voxel);
    let (mut holes, mut extra) = (Vec::new(), Vec::new());
    for (x, y) in pixels() {
        let (origin, dir) = view.local_ray(x, y);
        let shown = is_drawn(&drawn, (x, y));
        if !shown && ray_meets_box(origin, dir, half - margin) {
            holes.push((x, y));
        }
        if shown && !ray_meets_box(origin, dir, half + margin) {
            extra.push((x, y));
        }
    }
    assert!(holes.is_empty(), "holes in the slab at {holes:?}");
    assert!(extra.is_empty(), "drawn past the slab's faces at {extra:?}");
}

/// The raymarcher only sees the field inside its proxy box, so the box must cover the grid
/// wherever the mesh sits, not just around the mesh's origin.
#[test]
fn the_proxy_box_covers_the_grid_of_a_mesh_away_from_its_origin() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let sphere = spawn_sphere(&mut app, Vec3::new(0.5, 2.0, -1.0), RADIUS);

    let mut mesh = None;
    update_until(&mut app, "the raymarch target", |world| {
        let mut targets = world.query::<(&RaymarchRenderTarget, &Mesh3d)>();
        mesh = targets
            .iter(world)
            .find(|(t, _)| t.source_entity == sphere)
            .map(|(_, mesh)| mesh.0.clone());
        mesh.is_some()
    });
    let world = app.world();
    let grid = world.get::<SdfData>(sphere).unwrap().grid.bounds();
    let mesh = world
        .resource::<Assets<Mesh>>()
        .get(&mesh.unwrap())
        .unwrap();
    let positions = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .and_then(|positions| positions.as_float3())
        .unwrap();
    let (min, max) = positions
        .iter()
        .map(|&p| Vec3::from(p))
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), p| {
            (min.min(p), max.max(p))
        });
    let tolerance = 1e-4 * grid.extent().max_element();
    assert!(
        min.abs_diff_eq(grid.min, tolerance) && max.abs_diff_eq(grid.max, tolerance),
        "the box spans {min}..{max}, the grid {}..{}",
        grid.min,
        grid.max
    );
}

/// The step-count view draws every ray through the grid, hit or not, coloured by how many
/// times it sampled the field. Rays that graze the sphere creep along it in small steps,
/// so they sample more than rays that meet it head on.
#[test]
fn the_step_count_view_shows_where_rays_work_hardest() {
    if !has_gpu() {
        return;
    }
    let rendered = render(&Setup {
        view: PreviewView::StepCount,
        ..default()
    });
    let view = &rendered.view;
    let voxel = rendered.voxel;
    // The ramp's red minus blue rises steadily from -1 to 1 with the count.
    let samples = |(x, y): (u32, u32)| {
        let c = rendered.raymarched.get_color_at(x, y).unwrap().to_linear();
        (c.red - c.blue + 1.0) / 2.0 * STEP_COUNT_SCALE as f32
    };
    let mean = |pixels: &[(u32, u32)]| {
        pixels.iter().map(|&p| samples(p)).sum::<f32>() / pixels.len() as f32
    };
    let away_from_probes = || pixels().filter(|&(x, y)| !near_probe(x, y));

    let misses: Vec<_> = away_from_probes()
        .filter(|&(x, y)| view.miss_distance(x, y) > RADIUS + 4.0 * voxel)
        .filter(|&p| is_drawn(&rendered.raymarched, p))
        .collect();
    assert!(!misses.is_empty(), "no ray that misses the sphere is drawn");

    let grazing: Vec<_> = away_from_probes()
        .filter(|&(x, y)| {
            let miss = view.miss_distance(x, y);
            miss > RADIUS + voxel && miss < RADIUS + 3.0 * voxel
        })
        .collect();
    let head_on = samples(MIDDLE);
    let grazing = mean(&grazing);
    assert!(
        head_on < STEP_COUNT_SCALE as f32 / 4.0,
        "a ray meeting the sphere head on took {head_on} samples"
    );
    assert!(
        grazing > head_on,
        "rays grazing the sphere took {grazing} samples on average, no more than one \
         meeting it head on, {head_on}"
    );
}
