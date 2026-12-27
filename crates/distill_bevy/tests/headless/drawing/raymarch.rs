//! Tests the raymarcher by drawing into images and comparing them with the sphere that was
//! voxelized.
//!
//! Each test draws the voxelized sphere with the raymarcher. As a reference, it also draws the
//! source mesh with the same material, transform and light, from the same relative viewpoint.
//! The raymarched image is checked in three ways: its outline against the exact sphere, its
//! depth with cubes just in front of and behind the surface, and its shading against the
//! reference.

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::tonemapping::Tonemapping,
    math::Affine3A,
    prelude::*,
};

use crate::{
    Slot, add_pipeline, add_script, capture, headless_app, new_image, spawn_mesh, spawn_sphere,
    update_until,
};
use distill_bevy::{
    BvhTargetMarker, PipelineStatus, PipelineStep, PreviewView, RaymarchMaterial,
    RaymarchRenderTarget, SIGN_EDGE_COLOR, SIGN_SCALE_VOXELS, SIGN_THICK_COLOR, SIGN_THIN_COLOR,
    STEP_COUNT_SCALE, SdfData, SdfPipeline, VoxelResolution, VoxelizeTargetMarker,
};
use distill_core::SdfGrid;
use test_tag::tag;

const RADIUS: f32 = 1.0;
const IMAGE_SIZE: u32 = 128;
const MIDDLE: (u32, u32) = (IMAGE_SIZE / 2, IMAGE_SIZE / 2);
/// A colour that the green spheres cannot reflect, so that even their unlit side stands out.
const CLEAR: Color = Color::srgb(0.0, 0.0, 1.0);
/// This is bright enough to see the shading, but not so bright that the image saturates.
const LIGHT_LUX: f32 = 2_000.0;
/// How much the raymarched shading may differ from the mesh's, in linear light, where the lit
/// side of the sphere is about 0.9. On a Radeon GPU, the error over all tests is at most 0.0002
/// on average and 0.0073 at worst. The worst case is about two steps of the 8-bit image from
/// which it is read.
const MEAN_SHADING_ERROR: f32 = 0.001;
const MAX_SHADING_ERROR: f32 = 0.015;
/// The same limit for the tube of the torus, where the error is 0.0009 on average and 0.009 at
/// worst. Most of it is near the tube's outline. There, the tube is seen nearly edge-on and its
/// normal turns quickly across the surface, so the slightest difference in the surface's
/// position shows.
const TUBE_MEAN_SHADING_ERROR: f32 = 0.002;
const TUBE_MAX_SHADING_ERROR: f32 = 0.02;
/// How close to the outline, in voxels, a ray may either hit or miss. On a Radeon GPU, no ray on
/// the wrong side is further away than 0.006 voxels.
const OUTLINE_BAND_VOXELS: f32 = 0.1;
/// How far in front of and behind the surface the near faces of the depth probes are, in voxels.
/// On a Radeon GPU, the depth is right to within 0.02 voxels.
const PROBE_GAP_VOXELS: f32 = 0.1;
/// How far the surface in the sign view may be from the sphere's, in voxels. On a Radeon GPU,
/// where the colours can be read back precisely, the lengths that it shows put the surface
/// within 0.015 voxels.
const SIGN_RADIUS_VOXELS: f32 = 0.05;
/// The layer for the source mesh and its camera, which keeps them separate from the raymarched
/// scene.
const REFERENCE_LAYER: RenderLayers = RenderLayers::layer(1);
/// The pixels at which a probe cube is placed, one just in front of the surface and one just
/// behind it.
const FRONT_PROBE: (u32, u32) = (IMAGE_SIZE / 2 + IMAGE_SIZE / 8, IMAGE_SIZE / 2);
const BACK_PROBE: (u32, u32) = (IMAGE_SIZE / 2 - IMAGE_SIZE / 8, IMAGE_SIZE / 2);

/// Where the sphere is drawn, and from where it is seen.
struct Setup {
    /// The camera's position relative to the sphere's centre, in world space.
    camera_offset: Vec3,
    /// The vertical field of view. The images are square.
    fov: f32,
    rotation: Quat,
    scale: Vec3,
    view: PreviewView,
    /// A script step that the field runs through, if any.
    script: Option<&'static str>,
    shape: Shape,
    /// The point that the camera looks at, in the shape's own space. The camera is
    /// `camera_offset` away from it.
    target: Vec3,
    /// The resolution at which the shape is voxelized, if it is not the usual one for the tests.
    resolution: Option<u32>,
}

/// What is voxelized and drawn.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// A sphere of `RADIUS` at the origin, with depth probes in front of and behind it.
    Sphere,
    /// A torus around the Y axis. Its tube has a radius of `TUBE_RADIUS`, so compared to its
    /// voxels it curves far more tightly than the sphere.
    Torus,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            camera_offset: 4.0 * RADIUS * Vec3::Z,
            fov: std::f32::consts::FRAC_PI_4,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            view: PreviewView::Shaded,
            script: None,
            shape: Shape::Sphere,
            target: Vec3::ZERO,
            resolution: None,
        }
    }
}

/// A camera that looks at the sphere, which is at the origin of its own space.
struct View {
    camera: Transform,
    tan_half_fov: f32,
    world_from_local: Affine3A,
}

impl View {
    fn new(setup: &Setup, object: &Transform) -> Self {
        let target = object.transform_point(setup.target);
        Self {
            camera: Transform::from_translation(target + setup.camera_offset)
                .looking_at(target, Vec3::Y),
            tan_half_fov: (setup.fov / 2.0).tan(),
            world_from_local: object.compute_affine(),
        }
    }

    /// A camera for this view that draws into `image`.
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

    /// The unit direction of the ray through the middle of pixel `(x, y)`, in world space. The
    /// rows of an image go downwards.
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

    /// How far from the sphere's centre the ray through `(x, y)` passes, in the sphere's own
    /// space.
    fn miss_distance(&self, x: u32, y: u32) -> f32 {
        let (origin, dir) = self.local_ray(x, y);
        let along = origin.dot(dir);
        (origin.length_squared() - along * along).max(0.0).sqrt()
    }

    /// Where the ray through `(x, y)` first meets the sphere, in world space. The ray must hit
    /// it.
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
    /// The size of a voxel, in the sphere's space.
    voxel: f32,
    grid: SdfGrid,
    raymarched: Image,
    reference: Image,
}

/// Voxelizes a sphere, and draws it both with the raymarcher and as a mesh, as `setup`
/// describes.
fn render(setup: &Setup) -> Rendered {
    let mut app = headless_app();
    app.insert_resource(ClearColor(CLEAR))
        .insert_resource(GlobalAmbientLight::NONE)
        .insert_resource(setup.view);
    if let Some(resolution) = setup.resolution {
        app.insert_resource(VoxelResolution(resolution));
    }
    let sphere = match setup.shape {
        Shape::Sphere => spawn_sphere(&mut app, Vec3::ZERO, RADIUS),
        Shape::Torus => spawn_mesh(&mut app, torus()),
    };
    if let Some(text) = setup.script {
        let script = add_script(&mut app, text);
        let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
        app.world_mut()
            .entity_mut(sphere)
            .insert(SdfPipeline::new(pipeline));
    }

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
    // A step can make the grid grow after its first run, which moves the preview.
    if setup.script.is_some() {
        update_until(&mut app, "the pipeline to settle", |world| {
            world
                .get::<PipelineStatus>(sphere)
                .is_some_and(PipelineStatus::is_settled)
        });
    }
    let grid = app.world().get::<SdfData>(sphere).unwrap().grid;
    let world = app.world_mut();

    // Turn and stretch the mesh at the origin, as the app does when it places a model. The
    // raymarched sphere is a child of the mesh, next to it, so it turns and stretches too. Its
    // place in the world is the mesh's transform applied to its own. Each camera only sees its
    // own sphere.
    let reference_object = Transform {
        rotation: setup.rotation,
        scale: setup.scale,
        ..default()
    };
    let raymarched_object =
        reference_object.mul_transform(*world.get::<Transform>(target).unwrap());
    let view = View::new(setup, &raymarched_object);
    let reference_view = View::new(setup, &reference_object);

    let raymarched = new_image(world, IMAGE_SIZE);
    let reference = new_image(world, IMAGE_SIZE);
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

    // The light comes from the front, above and to the right of the default view, so that the
    // shading depends on every component of the normals.
    world.spawn((
        DirectionalLight {
            illuminance: LIGHT_LUX,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.5, -0.5, -1.0), Vec3::Y),
        RenderLayers::from_layers(&[0, 1]),
    ));

    // The raymarcher writes the depth of the surface that it finds. A cube whose near face is
    // PROBE_GAP_VOXELS in front of the surface must be visible, and one whose near face is as
    // far behind it must be hidden. Each cube faces along its ray, so that its near face is
    // perpendicular to the ray. The offsets are scaled so that they are at least that long in
    // the sphere's space.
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
    let offset = (1.0 + PROBE_GAP_VOXELS) * grid.voxel_size * setup.scale.max_element();
    let probes = if setup.shape == Shape::Sphere {
        [(FRONT_PROBE, -1.0), (BACK_PROBE, 1.0)].as_slice()
    } else {
        &[]
    };
    for &((x, y), side) in probes {
        let position = view.hit(x, y) + view.ray(x, y) * side * offset;
        world.spawn((
            Mesh3d(probe_mesh.clone()),
            MeshMaterial3d(probe_material.clone()),
            Transform::from_translation(position).looking_to(view.ray(x, y), Vec3::Y),
        ));
    }

    // In the first frames, some materials may not be ready yet, so capture until they are
    // visible.
    let (raymarched_slot, reference_slot) = (Slot::default(), Slot::default());
    let mut frames = None;
    update_until(&mut app, "both spheres and the probe", |world| {
        let raymarched_frame = raymarched_slot.lock().unwrap().take();
        let reference_frame = reference_slot.lock().unwrap().take();
        if let (Some(drawn), Some(mesh)) = (raymarched_frame, reference_frame)
            && is_drawn(&drawn, MIDDLE)
            && (probes.is_empty() || is_probe(&drawn, FRONT_PROBE))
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
        grid,
        raymarched,
        reference,
    }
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

/// Whether `(x, y)` is within a few pixels of a probe. The edges of a probe blend into the
/// pixels next to it.
fn near_probe(x: u32, y: u32) -> bool {
    [FRONT_PROBE, BACK_PROBE]
        .iter()
        .any(|&(px, py)| x.abs_diff(px) <= 3 && y.abs_diff(py) <= 3)
}

/// The green channel in linear light, which is proportional to the light that reaches the eye.
fn linear_green(image: &Image, (x, y): (u32, u32)) -> f32 {
    image.get_color_at(x, y).unwrap().to_linear().green
}

fn pixels() -> impl Iterator<Item = (u32, u32)> {
    (0..IMAGE_SIZE).flat_map(|y| (0..IMAGE_SIZE).map(move |x| (x, y)))
}

/// Away from the probes, a pixel shows the sphere exactly if its ray meets the sphere. Rays that
/// pass within `OUTLINE_BAND_VOXELS` of the outline may do either, because the field is
/// interpolated between voxels.
fn assert_outline(rendered: &Rendered) {
    let wrong: Vec<_> = pixels()
        .filter(|&(x, y)| {
            let miss = rendered.view.miss_distance(x, y);
            !near_probe(x, y)
                && (miss - RADIUS).abs() >= OUTLINE_BAND_VOXELS * rendered.voxel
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

/// The shading depends on the normals. Inside the outline, each pixel must therefore be about as
/// bright as in the drawing of the mesh, which has smooth normals of its own.
fn assert_shading(rendered: &Rendered) {
    let inside = pixels()
        .filter(|&(x, y)| !near_probe(x, y) && rendered.view.miss_distance(x, y) < 0.9 * RADIUS);
    assert_shading_at(rendered, inside, MEAN_SHADING_ERROR, MAX_SHADING_ERROR);
}

/// Checks that the shading at `pixels` is as bright as the mesh's, to within `mean_error` on
/// average and `max_error` at worst.
fn assert_shading_at(
    rendered: &Rendered,
    pixels: impl Iterator<Item = (u32, u32)>,
    mean_error: f32,
    max_error: f32,
) {
    let errors: Vec<_> = pixels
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
        mean < mean_error && worst < max_error,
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
    assert_drawn_like_the_mesh(&Setup::default());
}

/// This field is four times as steep as a distance. It has the same surface and normals as the
/// sphere, but its values are four times the distance to the surface, so rays that trusted them
/// would step through the sphere. The preview measures how steep the field is, and makes its
/// steps that much shorter.
#[test]
fn draws_a_field_steeper_than_a_distance() {
    assert_drawn_like_the_mesh(&Setup {
        script: Some("fn sdf(p: vec3<f32>, d: f32) -> f32 { return 4.0 * d; }"),
        ..default()
    });
}

/// The raymarcher draws the far side of the box, so it also works with the camera inside the
/// box. Near a corner, the camera is inside the box but outside the sphere.
#[test]
fn draws_the_sdf_from_inside_its_box() {
    let setup = Setup {
        camera_offset: Vec3::splat(0.9 * RADIUS),
        fov: 100f32.to_radians(),
        ..default()
    };
    // The plugin's grid has a margin of a few voxels, so its box reaches further than 1.03
    // radii.
    assert!(setup.camera_offset.max_element() < 1.03 * RADIUS);
    assert!(setup.camera_offset.length() > RADIUS);
    assert_drawn_like_the_mesh(&setup);
}

/// The target is turned, and stretched unevenly. The raymarcher must follow its matrices when
/// they change, and transform its normals with the inverse transpose.
#[test]
fn draws_a_turned_and_stretched_sdf() {
    assert_drawn_like_the_mesh(&Setup {
        camera_offset: 5.0 * RADIUS * Vec3::Z,
        rotation: Quat::from_euler(EulerRot::XYZ, 0.3, 0.5, 0.2),
        scale: Vec3::new(1.0, 1.4, 0.7),
        ..default()
    });
}

/// Whether the ray from `origin` along `dir` passes through the box that is centred on the
/// origin and has the half extents `half`.
fn ray_meets_box(origin: Vec3, dir: Vec3, half: Vec3) -> bool {
    let inverse = dir.recip();
    let a = (-half - origin) * inverse;
    let b = (half - origin) * inverse;
    let near = a.min(b).max_element();
    let far = a.max(b).min_element();
    near <= far && far > 0.0
}

/// A slab two voxels thick, seen nearly edge-on. If sphere tracing stepped the whole value of
/// the interpolated field, it could cross the slab between two samples and leave holes.
#[test]
fn draws_a_thin_slab_at_a_grazing_angle() {
    // Look at the middle of the slab from about 1° above its plane.
    assert_slab_drawn(
        Vec3::new(1.0, 0.008, 1.0),
        1.5..3.0,
        &Setup {
            camera_offset: Vec3::new(0.0, 0.05, 3.0),
            fov: 30f32.to_radians(),
            ..default()
        },
    );
}

/// A slab six units long. Its field is a distance near the slab, but becomes eight times as
/// large far away from it. Because of that jump, the whole field counts as eight times as steep
/// as a distance. Near the slab, every step is therefore only an eighth of what it could be, or
/// the smallest step.
///
/// The camera is a voxel and a half above the near end of the slab, and looks along it. Some
/// rows of pixels look a few hundredths of a degree downwards. They meet the slab more than 512
/// voxels away, after more than 2048 of the smallest steps. A march without enough steps for the
/// grid's length would stop before that and leave holes.
#[test]
fn draws_a_long_slab_at_a_grazing_angle_through_a_steep_field() {
    let top = 0.01;
    let eye = top + 0.013;
    assert_slab_drawn(
        Vec3::new(0.05, top, 3.0),
        1.5..3.0,
        &Setup {
            camera_offset: Vec3::new(0.0, 0.0, 6.3),
            fov: 2f32.to_radians(),
            target: Vec3::new(0.0, eye, -3.0),
            script: Some(
                "fn sdf(p: vec3<f32>, d: f32) -> f32 { return select(d, 8.0 * d, d > 0.1); }",
            ),
            ..default()
        },
    );
}

/// Draws a slab with the half extents `half`, which must be `thickness` voxels thick. Checks
/// that it has no holes and is not drawn far beyond its faces. Of `setup`, only the camera, the
/// field of view, the target and the script are used.
fn assert_slab_drawn(half: Vec3, thickness: std::ops::Range<f32>, setup: &Setup) {
    let mut app = headless_app();
    app.insert_resource(ClearColor(CLEAR));
    let world = app.world_mut();
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::from_size(2.0 * half));
    // The source mesh is only drawn for cameras that look at its layer, and there are none.
    let slab = world
        .spawn((
            VoxelizeTargetMarker,
            BvhTargetMarker,
            Mesh3d(mesh),
            REFERENCE_LAYER,
        ))
        .id();
    if let Some(text) = setup.script {
        let script = add_script(&mut app, text);
        let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
        app.world_mut()
            .entity_mut(slab)
            .insert(SdfPipeline::new(pipeline));
    }

    let mut target = None;
    update_until(&mut app, "the raymarch target", |world| {
        let mut targets = world.query::<(Entity, &RaymarchRenderTarget)>();
        target = targets
            .iter(world)
            .find(|(_, t)| t.source_entity == slab)
            .map(|(entity, _)| entity);
        target.is_some()
    });
    if setup.script.is_some() {
        update_until(&mut app, "the pipeline to settle", |world| {
            world
                .get::<PipelineStatus>(slab)
                .is_some_and(PipelineStatus::is_settled)
        });
    }
    let world = app.world_mut();
    let voxel = world.get::<SdfData>(slab).unwrap().grid.voxel_size;
    let voxels = 2.0 * half.y / voxel;
    assert!(
        thickness.contains(&voxels),
        "the slab should be {thickness:?} voxels thick, not {voxels}"
    );

    let object = *world.get::<Transform>(target.unwrap()).unwrap();
    let view = View::new(setup, &object);
    let image = new_image(world, IMAGE_SIZE);
    world.spawn(view.spawn_camera(setup, &image));

    // In the first frames, the material may not be ready yet. Take the first frame that shows
    // the slab, or the last of a few. If the slab is never drawn, the test then fails because of
    // holes.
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

    // Rays that pass inside the slab must show it, and rays that pass well outside must not.
    // Within a quarter of a voxel of its faces, either is allowed.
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

/// The raymarcher only sees the field inside its box. The box must therefore cover the grid
/// wherever the mesh is, and not just the area around the mesh's origin.
#[test]
fn the_proxy_box_covers_the_grid_of_a_mesh_away_from_its_origin() {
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

/// The step-count view draws every ray through the grid, whether or not it hits anything, and
/// colours it by how many times it sampled the field. Rays that graze the sphere creep along it
/// in small steps, so they sample more often than rays that hit it straight on.
#[test]
fn the_step_count_view_shows_where_rays_work_hardest() {
    let rendered = render(&Setup {
        view: PreviewView::StepCount,
        ..default()
    });
    let view = &rendered.view;
    let voxel = rendered.voxel;
    // On this colour scale, red minus blue rises steadily with the count, from -1 to 1.
    let samples = |(x, y): (u32, u32)| {
        let c = rendered.raymarched.get_color_at(x, y).unwrap().to_linear();
        (c.red - c.blue + 1.0) / 2.0 * STEP_COUNT_SCALE as f32
    };
    let mean = |pixels: &[(u32, u32)]| {
        pixels.iter().map(|&p| samples(p)).sum::<f32>() / pixels.len() as f32
    };
    let away_from_probes = || pixels().filter(|&(x, y)| !near_probe(x, y));

    let misses: Vec<_> = away_from_probes()
        .filter(|&(x, y)| view.miss_distance(x, y) > RADIUS + 24.0 * voxel)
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

/// The length inside the solid that a pixel of the sign view shows, in voxels. It is read from
/// the green channel, which rises steadily from the thin colour to the thick one.
fn sign_voxels(image: &Image, pixel: (u32, u32)) -> f32 {
    let green = image
        .get_color_at(pixel.0, pixel.1)
        .unwrap()
        .to_srgba()
        .green;
    voxels_of_green(green)
}

/// The lengths inside the solid, in voxels, that the pixel's green could stand for, given that
/// it was rounded to 8 bits. The range gets wider towards the thick colour, where the colour
/// changes more slowly.
fn sign_voxels_range(image: &Image, pixel: (u32, u32)) -> std::ops::Range<f32> {
    let green = image
        .get_color_at(pixel.0, pixel.1)
        .unwrap()
        .to_srgba()
        .green;
    let half_step = 0.5 / 255.0;
    voxels_of_green(green - half_step)..voxels_of_green(green + half_step)
}

/// The length inside the solid, in voxels, whose colour has this green value in sRGB.
fn voxels_of_green(srgb_green: f32) -> f32 {
    let green = LinearRgba::from(Srgba::new(0.0, srgb_green, 0.0, 1.0)).green;
    let h = (green - SIGN_THIN_COLOR[1]) / (SIGN_THICK_COLOR[1] - SIGN_THIN_COLOR[1]);
    -SIGN_SCALE_VOXELS * (1.0 - h.clamp(0.0, 0.999)).ln()
}

fn is_sign_error(image: &Image, (x, y): (u32, u32)) -> bool {
    let c = image.get_color_at(x, y).unwrap().to_linear();
    let [r, g, b] = SIGN_EDGE_COLOR;
    (c.red - r).abs() < 0.02 && (c.green - g).abs() < 0.02 && (c.blue - b).abs() < 0.02
}

/// The sign view draws each ray by how much of it is inside the solid. For a sphere, a ray that
/// passes `m` from the centre is inside for `2 √(R² - m²)`. Rays that miss are not drawn, and no
/// ray shows a wrong sign.
#[test]
fn the_sign_view_shows_how_much_of_each_ray_is_inside() {
    let rendered = render(&Setup {
        view: PreviewView::Sign,
        ..default()
    });
    let (view, voxel, image) = (&rendered.view, rendered.voxel, &rendered.raymarched);
    let away_from_probes = || pixels().filter(|&(x, y)| !near_probe(x, y));

    for (x, y) in away_from_probes() {
        let miss = view.miss_distance(x, y);
        if miss > RADIUS + voxel {
            assert!(
                !is_drawn(image, (x, y)),
                "a ray missing the sphere at ({x}, {y}) is drawn"
            );
        }
        assert!(
            !is_sign_error(image, (x, y)),
            "({x}, {y}) is marked a sign error"
        );
    }

    // Near the outline, the length inside changes quickly with the radius. Each pixel is
    // therefore compared with spheres that are SIGN_RADIUS_VOXELS smaller and larger: the
    // lengths that its colour could stand for must overlap the range between them. Long lengths
    // are left out, because the colour changes too slowly there to be read back.
    let chord = |radius: f32, miss: f32| 2.0 * (radius * radius - miss * miss).max(0.0).sqrt();
    let mut checked = 0;
    for (x, y) in away_from_probes() {
        let miss = view.miss_distance(x, y);
        let exact = chord(RADIUS, miss) / voxel;
        if !(2.0..3.0 * SIGN_SCALE_VOXELS).contains(&exact) {
            continue;
        }
        let low = chord(RADIUS - SIGN_RADIUS_VOXELS * voxel, miss) / voxel;
        let high = chord(RADIUS + SIGN_RADIUS_VOXELS * voxel, miss) / voxel;
        let shown = sign_voxels_range(image, (x, y));
        assert!(
            shown.start <= high && shown.end >= low,
            "({x}, {y}) shows {shown:?} voxels inside, the chord is {exact} ({low} to {high})"
        );
        checked += 1;
    }
    assert!(checked > 50, "only {checked} pixels near the outline");
    assert!(
        sign_voxels(image, MIDDLE) > sign_voxels(image, (MIDDLE.0 + IMAGE_SIZE / 4, MIDDLE.1)),
        "the middle, the longest chord, is not the brightest"
    );
}

/// If a ray is inside the solid where it leaves the grid, a sign is wrong and the ray is drawn
/// red. Here, a step makes the far side of the grid inside, as can happen for a mesh with a
/// hole. This area is wider than the sphere, and the grid makes room for it, so rays beside the
/// sphere leave the grid through that side.
#[test]
fn the_sign_view_marks_the_inside_at_the_grids_edge() {
    let rendered = render(&Setup {
        view: PreviewView::Sign,
        script: Some(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 if (p.z < -0.5 && length(p.xy) < 2.0) { return -1.0; }
                 return d;
             }",
        ),
        ..default()
    });
    let (view, voxel, image) = (&rendered.view, rendered.voxel, &rendered.raymarched);
    assert!(
        is_sign_error(image, MIDDLE),
        "the ray through the middle is not red"
    );
    let beside = pixels()
        .filter(|&(x, y)| !near_probe(x, y))
        .find(|&(x, y)| {
            let miss = view.miss_distance(x, y);
            miss > RADIUS + 2.0 * voxel && miss < RADIUS + 4.0 * voxel
        })
        .unwrap();
    assert!(
        is_sign_error(image, beside),
        "a ray beside the sphere at {beside:?} is not red"
    );
}

/// The radius of the torus's tube. This is about 3.7 voxels of its grid.
const TUBE_RADIUS: f32 = 0.05;

/// A torus of radius 1 around the Y axis, with a tube of radius `TUBE_RADIUS`. It is fine enough
/// for its facets to lie inside the exact shape by less than a hundredth of a voxel in both
/// directions.
fn torus() -> Mesh {
    Torus::new(RADIUS - TUBE_RADIUS, RADIUS + TUBE_RADIUS)
        .mesh()
        .minor_resolution(96)
        .major_resolution(1024)
        .build()
}

/// Compared to its voxels, the tube curves tightly: its radius is about 3.7 voxels, with
/// seventeen pixels for each voxel. The shading must still match the mesh's. Pixels within three
/// pixels of the tube's outline are left out.
///
/// On a curve this smooth, the filter used for the normals makes little difference. Central
/// differences of the linearly interpolated field give a shading within two 8-bit steps of the
/// tricubic B-spline's.
#[test]
fn shades_a_thin_tube_like_the_mesh() {
    let rendered = render(&Setup {
        shape: Shape::Torus,
        target: RADIUS * Vec3::X,
        camera_offset: Vec3::new(0.25, 0.12, 0.08),
        fov: 20f32.to_radians(),
        ..default()
    });
    // The tube's outline may lie just outside the image, so also leave out pixels that close to
    // the edge.
    let margin = 3;
    let drawn_around = |(x, y): (u32, u32)| {
        let inner = margin..IMAGE_SIZE - margin;
        inner.contains(&x)
            && inner.contains(&y)
            && (x - margin..=x + margin).all(|nx| {
                (y - margin..=y + margin).all(|ny| {
                    is_drawn(&rendered.raymarched, (nx, ny))
                        && is_drawn(&rendered.reference, (nx, ny))
                })
            })
    };
    let tube: Vec<_> = pixels().filter(|&p| drawn_around(p)).collect();
    assert!(tube.len() > 1000, "only {} pixels of the tube", tube.len());
    assert_shading_at(
        &rendered,
        tube.into_iter(),
        TUBE_MEAN_SHADING_ERROR,
        TUBE_MAX_SHADING_ERROR,
    );
}

/// A ray crosses a cell without a brick in a single step, however steep the field is near the
/// surface. This field is eight times as steep as a distance within a few voxels of the sphere,
/// so rays are marched eight times as carefully there. Because it is steep, the cells around the
/// sphere have bricks. Rays further away cross only empty cells, and must take about one sample
/// for each.
#[test]
fn rays_cross_cells_without_bricks_in_one_step() {
    rays_cross_cells_in_one_step_at(None);
}

/// The same as [`rays_cross_cells_without_bricks_in_one_step`], but on a grid with one voxel
/// more than a whole number of cells. Its last cell is a single layer, which the cell before it
/// reads.
#[tag(slow)]
#[test]
fn rays_cross_the_last_cells_of_a_grid_of_8k_plus_1_voxels_in_one_step() {
    rays_cross_cells_in_one_step_at(Some(129));
}

/// The number of the grid's cells that the ray through `(x, y)` passes through.
fn cells_crossed(rendered: &Rendered, (x, y): (u32, u32)) -> u32 {
    let (origin, dir) = rendered.view.local_ray(x, y);
    let grid = &rendered.grid;
    let bounds = grid.bounds();
    let (a, b) = ((bounds.min - origin) / dir, (bounds.max - origin) / dir);
    let enter = a.min(b).max_element().max(0.0);
    let exit = a.max(b).min_element();
    if exit <= enter {
        return 0;
    }
    // The cells start at the centre of the first voxel.
    let cell = |t: f32| {
        let voxels = (origin + dir * t - bounds.min) / grid.voxel_size - 0.5;
        (voxels / distill_core::BRICK as f32).floor().as_ivec3()
    };
    let crossed = (cell(exit) - cell(enter)).abs();
    1 + crossed.element_sum() as u32
}

fn rays_cross_cells_in_one_step_at(resolution: Option<u32>) {
    let steep_near_the_surface = Some(
        "fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return select(d, 8.0 * d, abs(d) < 0.05);
         }",
    );
    assert_drawn_like_the_mesh(&Setup {
        script: steep_near_the_surface,
        resolution,
        ..default()
    });
    let rendered = render(&Setup {
        view: PreviewView::StepCount,
        script: steep_near_the_surface,
        resolution,
        ..default()
    });
    if let Some(resolution) = resolution {
        // Room adds whole cells, so the last cell is still a single layer.
        assert!(rendered.grid.resolution.min_element() >= resolution);
        assert_eq!(rendered.grid.resolution % distill_core::BRICK, UVec3::ONE);
    }
    let view = &rendered.view;
    let voxel = rendered.voxel;
    let samples = |(x, y): (u32, u32)| {
        let c = rendered.raymarched.get_color_at(x, y).unwrap().to_linear();
        (c.red - c.blue + 1.0) / 2.0 * STEP_COUNT_SCALE as f32
    };
    let far: Vec<_> = pixels()
        .filter(|&(x, y)| !near_probe(x, y))
        .filter(|&(x, y)| view.miss_distance(x, y) > RADIUS + 24.0 * voxel)
        .filter(|&p| is_drawn(&rendered.raymarched, p))
        .collect();
    assert!(!far.is_empty(), "no ray far from the sphere is drawn");
    // Allow one sample for each cell, one for the start, and one because the colour is rounded.
    // If the rays were marched by the field, at an eighth of each value, they would take more.
    for &(x, y) in &far {
        let (samples, cells) = (samples((x, y)), cells_crossed(&rendered, (x, y)));
        assert!(
            samples <= cells as f32 + 2.0,
            "the ray at ({x}, {y}), far from the sphere, took {samples} samples to cross \
             {cells} cells"
        );
    }
}
