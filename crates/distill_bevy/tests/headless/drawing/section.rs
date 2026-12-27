//! Tests the section by drawing it into images. A plane through the middle of a voxelized sphere
//! is seen straight on, both from the side that is cut away and from the side that is kept.
//! Another plane is tilted relative to the view.

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::tonemapping::Tonemapping,
    prelude::*,
};

use crate::{Slot, capture, headless_app, new_image, spawn_sphere, update_until};
use distill_bevy::{RaymarchRenderTarget, SdfData, SectionView};
use test_tag::tag;

const RADIUS: f32 = 1.0;
const IMAGE_SIZE: u32 = 128;
const MIDDLE: (u32, u32) = (IMAGE_SIZE / 2, IMAGE_SIZE / 2);
/// The distance from the camera to the sphere's centre, along +Z.
const DISTANCE: f32 = 4.0;
const FOV: f32 = std::f32::consts::FRAC_PI_4;
/// Neither the sphere nor either side of the plane can have this colour.
const CLEAR: Color = Color::srgb(1.0, 0.0, 1.0);

/// Where the ray through pixel `(x, y)` meets the plane through the sphere's centre that is
/// perpendicular to Z, relative to that centre. The rows of an image go downwards.
fn on_plane(x: u32, y: u32) -> Vec2 {
    let ndc = |i: u32| (i as f32 + 0.5) / IMAGE_SIZE as f32 * 2.0 - 1.0;
    Vec2::new(ndc(x), -ndc(y)) * reach()
}

/// The ray from the camera through pixel `(x, y)`, relative to the sphere's centre. The rows of
/// an image go downwards.
fn ray(x: u32, y: u32) -> (Vec3, Vec3) {
    let ndc = |i: u32| (i as f32 + 0.5) / IMAGE_SIZE as f32 * 2.0 - 1.0;
    let slope = (FOV / 2.0).tan();
    (
        DISTANCE * Vec3::Z,
        Vec3::new(ndc(x) * slope, -ndc(y) * slope, -1.0),
    )
}

/// Half the width that the image covers on the plane.
fn reach() -> f32 {
    DISTANCE * (FOV / 2.0).tan()
}

/// Pixels closer than this to the sphere's outline or the grid's edge are not checked. The line
/// on the surface is two pixels wide, and the field is interpolated between voxels.
fn margin(voxel: f32) -> f32 {
    let pixel = 2.0 * reach() / IMAGE_SIZE as f32;
    3.0 * pixel.max(voxel)
}

/// Voxelizes a sphere, and draws it from +Z with a section through its centre that faces
/// `direction`. The side that the plane points to is cut away, or the other side if `flipped` is
/// true. Returns the image, the size of a voxel, and half the width of the grid.
fn render(direction: Vec3, flipped: bool) -> (Image, f32, f32) {
    let mut app = headless_app();
    app.insert_resource(ClearColor(CLEAR))
        .insert_resource(GlobalAmbientLight::NONE);
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, RADIUS);

    let mut target = None;
    update_until(&mut app, "the raymarch target", |world| {
        let mut targets = world.query::<(&RaymarchRenderTarget, &Transform)>();
        target = targets
            .iter(world)
            .find(|(t, _)| t.source_entity == sphere)
            .map(|(_, transform)| *transform);
        target.is_some()
    });
    let target = target.unwrap();
    let grid = app.world().get::<SdfData>(sphere).unwrap().grid;
    let world = app.world_mut();
    let mut section = SectionView {
        enabled: true,
        direction,
        flipped,
        position: 0.0,
    };
    section.position = section.position_through(&grid, Vec3::ZERO);
    world.insert_resource(section);
    // The source mesh is directly behind the preview, so keep it out of the image.
    world.entity_mut(sphere).insert(RenderLayers::layer(1));

    let image = new_image(world, IMAGE_SIZE);
    let centre = target.translation;
    world.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: FOV,
            ..default()
        }),
        RenderTarget::Image(image.clone().into()),
        Tonemapping::None,
        Transform::from_translation(centre + DISTANCE * Vec3::Z).looking_at(centre, Vec3::Y),
    ));
    world.spawn((
        DirectionalLight {
            illuminance: 2_000.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.5, -0.5, -1.0), Vec3::Y),
    ));

    // Once both the plane and the sphere are drawn, they are visible at these two pixels: one on
    // the plane outside the sphere, and the one in the middle.
    let half = grid.extent().x / 2.0;
    let beside = (0..IMAGE_SIZE)
        .map(|x| (x, IMAGE_SIZE / 2))
        .find(|&(x, y)| on_plane(x, y).x > -(RADIUS + half) / 2.0)
        .unwrap();
    let slot = Slot::default();
    let mut frame = None;
    update_until(&mut app, "the section", |world| {
        if let Some(drawn) = slot.lock().unwrap().take()
            && !is_clear(&drawn, MIDDLE)
            && !is_clear(&drawn, beside)
        {
            frame = Some(drawn);
            return true;
        }
        capture(world, &image, &slot);
        false
    });
    (frame.unwrap(), grid.voxel_size, half)
}

fn linear(image: &Image, (x, y): (u32, u32)) -> LinearRgba {
    image.get_color_at(x, y).unwrap().to_linear()
}

fn is_clear(image: &Image, pixel: (u32, u32)) -> bool {
    image.get_color_at(pixel.0, pixel.1).unwrap().to_srgba() == CLEAR.to_srgba()
}

fn pixels() -> impl Iterator<Item = (u32, u32)> {
    (0..IMAGE_SIZE).flat_map(|y| (0..IMAGE_SIZE).map(move |x| (x, y)))
}

/// The pixels for which `wrong` returns true, as a message, or `None` if there are none. Only
/// looks at pixels whose rays meet the plane perpendicular to Z at a point that is `selected`.
fn failures(
    what: &str,
    selected: impl Fn(Vec2) -> bool,
    wrong: impl Fn(LinearRgba) -> bool,
    image: &Image,
) -> Option<String> {
    failures_at(what, |(x, y)| selected(on_plane(x, y)), wrong, image)
}

/// The pixels among those `selected` for which `wrong` returns true, as a message, or `None` if
/// there are none.
fn failures_at(
    what: &str,
    selected: impl Fn((u32, u32)) -> bool,
    wrong: impl Fn(LinearRgba) -> bool,
    image: &Image,
) -> Option<String> {
    let bad: Vec<_> = pixels()
        .filter(|&pixel| selected(pixel))
        .filter(|&p| wrong(linear(image, p)))
        .map(|p| (p, linear(image, p)))
        .collect();
    (!bad.is_empty()).then(|| format!("{} pixels {what}, e.g. {:?}", bad.len(), &bad[..1]))
}

/// Outside the sphere but within the grid, the plane is partly transparent, so the background
/// colour shows through it, tinted. Outside the grid, there is no plane.
fn assert_plane_around_the_sphere(image: &Image, voxel: f32, half: f32) {
    let margin = margin(voxel);
    let around = |p: Vec2| p.length() > RADIUS + margin && p.abs().max_element() < half - margin;
    let off_grid = |p: Vec2| p.abs().max_element() > half + margin;
    let problems: Vec<_> = [
        failures(
            "around the sphere do not show the clear colour through the plane",
            around,
            |c| c.red < 0.45 || c.blue < 0.45 || c.green < 0.01,
            image,
        ),
        failures(
            "off the grid are not clear",
            off_grid,
            |c| c != CLEAR.to_linear(),
            image,
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}

/// Seen from the side that is cut away, the plane shows where it crosses the solid. It is
/// opaque, and is seen in place of the half of the sphere in front of it.
#[test]
fn the_cut_shows_from_the_side_cut_away() {
    let (image, voxel, half) = render(Vec3::Z, false);
    let inside = |p: Vec2| p.length() < RADIUS - margin(voxel);
    if let Some(problem) = failures(
        "inside the sphere do not show the opaque, blue inside of the plane",
        inside,
        |c| c.red > 0.25 || c.blue <= c.red || c.blue <= c.green,
        &image,
    ) {
        panic!("{problem}");
    }
    assert_plane_around_the_sphere(&image, voxel, half);
}

/// Seen from the side that is kept, the half of the sphere in front of the plane hides it, and
/// the plane is only visible around the sphere.
#[test]
fn the_kept_side_hides_the_cut() {
    let (image, voxel, half) = render(Vec3::Z, true);
    let facing = |p: Vec2| p.length() < 0.8 * RADIUS;
    if let Some(problem) = failures(
        "on the kept half of the sphere do not show its green surface",
        facing,
        |c| c.green <= c.red || c.green <= c.blue,
        &image,
    ) {
        panic!("{problem}");
    }
    assert_plane_around_the_sphere(&image, voxel, half);
}

/// A plane through the sphere's centre, tilted by 45° around X. The side above it, towards the
/// camera, is cut away. Every ray reaches the plane, either through the part that is cut away or
/// from the side that is kept behind it.
///
/// Wherever the plane crosses the solid, it is visible, opaque and blue. If a ray crosses the
/// plane outside the sphere and continues into the side that is kept, the sphere shows through
/// the plane. The plane is large enough to cross the grid at any angle, but is not drawn outside
/// the grid.
#[tag(real_gpu)]
#[test]
fn a_tilted_cut_shows_where_it_crosses_the_solid() {
    let normal = Vec3::new(0.0, 1.0, 1.0).normalize();
    let (image, voxel, half) = render(normal, false);
    let margin = margin(voxel);
    // Where the ray through a pixel meets the plane, and how close to the centre the ray passes.
    let meets = |(x, y)| {
        let (origin, towards) = ray(x, y);
        origin - towards * normal.dot(origin) / normal.dot(towards)
    };
    let passes = |(x, y)| {
        let (origin, towards) = ray(x, y);
        origin.cross(towards).length() / towards.length()
    };
    // The plane is tilted relative to the view. A pixel therefore covers more of it than of a
    // plane seen straight on, and the line on the surface is wider. Leave out as much of the
    // plane as three pixels cover, measured where each pixel meets it.
    let margin_at = |(x, y): (u32, u32)| {
        let here = meets((x, y));
        let across = meets((x + 1, y)).distance(here);
        let down = meets((x, y + 1)).distance(here);
        3.0 * across.max(down).max(voxel)
    };
    // Whether the ray through a pixel crosses the plane outside the sphere and then goes through
    // the sphere. All of the sphere that it passes through is then on the side that is kept.
    let kept_behind = |pixel: (u32, u32)| {
        let (origin, towards) = ray(pixel.0, pixel.1);
        let towards = towards.normalize();
        let margin = margin_at(pixel);
        let pass = passes(pixel);
        if pass > RADIUS - margin {
            return false;
        }
        let enters = -origin.dot(towards) - (RADIUS * RADIUS - pass * pass).sqrt();
        meets(pixel).distance(origin) < enters - margin
    };
    let behind = pixels().filter(|&pixel| kept_behind(pixel)).count();
    assert!(
        behind > 50,
        "only {behind} pixels see the kept sphere through the plane"
    );
    let problems: Vec<_> = [
        failures_at(
            "where the kept sphere lies behind the plane do not show its green through it",
            kept_behind,
            |c| c.green <= c.blue,
            &image,
        ),
        failures_at(
            "where the plane crosses the sphere do not show its opaque, blue inside",
            |pixel| meets(pixel).length() < RADIUS - margin_at(pixel),
            |c| c.red > 0.25 || c.blue <= c.red || c.blue <= c.green,
            &image,
        ),
        failures_at(
            "where the plane is off the grid and the sphere is missed are not clear",
            |pixel| {
                meets(pixel).abs().max_element() > half + margin && passes(pixel) > RADIUS + margin
            },
            |c| c != CLEAR.to_linear(),
            &image,
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}
