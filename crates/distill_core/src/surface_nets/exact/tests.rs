//! Meshes shapes whose surface is known from a formula.

use std::convert::Infallible;

use futures_lite::future::block_on;
use glam::{Quat, Vec2, Vec3};

use super::exact_mesh;
use crate::{Aabb, Bvh, Distances, Field, MeshCheck, SdfGrid, TriangleMesh, surface_nets};

mod accuracy;

/// A surface whose distance is given by a function.
struct Formula<F>(F);

impl<F: Fn(Vec3) -> f32> Distances for Formula<F> {
    type Error = Infallible;
    async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, Infallible> {
        Ok(points.iter().map(|point| self.0(*point)).collect())
    }
}

/// A grid of about 64 voxels along each side of a box around the origin.
fn grid(half: f32) -> SdfGrid {
    let bounds = Aabb::new(Vec3::splat(-half), Vec3::splat(half));
    SdfGrid::fit(&bounds, 64, 4).unwrap()
}

/// The usual mesh and the exact one of the surface where `distance` is 0. Both have to enclose a solid,
/// but triangles of the exact one may cut through each other.
fn meshes(grid: &SdfGrid, distance: impl Fn(Vec3) -> f32) -> [TriangleMesh; 2] {
    let values: Vec<f32> = (grid.indices())
        .map(|voxel| distance(grid.voxel_center(voxel)))
        .collect();
    let field = Field::new(*grid, &values).unwrap();
    let Ok(exact) = block_on(exact_mesh(&field, &mut Formula(distance)));
    let meshes = [block_on(surface_nets(&field)), exact];
    let [usual, mut exact] = meshes.each_ref().map(|mesh| block_on(MeshCheck::of(mesh)));
    // Moving the vertices onto the edges of the shape can make triangles cut through each other.
    exact.crossings.clear();
    for check in [usual, exact] {
        assert!(check.is_solid(), "the mesh is not solid: {check:?}");
    }
    meshes
}

/// The triangles of `mesh`, for finding the closest one quickly.
fn tree(mesh: &TriangleMesh) -> Bvh {
    let triangles: Vec<_> = mesh.iter_triangles().collect();
    Bvh::build(&triangles, 4).unwrap()
}

/// The average and the largest of `lengths`, in voxels.
fn mean_and_most(grid: &SdfGrid, lengths: impl Iterator<Item = f32>) -> (f32, f32) {
    let voxels: Vec<f32> = lengths.map(|length| length / grid.voxel_size).collect();
    let most = voxels.iter().copied().fold(0.0, f32::max);
    (voxels.iter().sum::<f32>() / voxels.len() as f32, most)
}

/// How far the middles of the triangles are from the surface, on average and at most, in voxels.
fn faces_off(mesh: &TriangleMesh, grid: &SdfGrid, distance: impl Fn(Vec3) -> f32) -> (f32, f32) {
    let off = mesh.iter_triangles().map(|t| distance(t.centroid()).abs());
    mean_and_most(grid, off)
}

/// How far `mesh` is from each of `points`, on average and at most, in voxels.
fn missed(mesh: &TriangleMesh, grid: &SdfGrid, points: &[Vec3]) -> (f32, f32) {
    let tree = tree(mesh);
    mean_and_most(
        grid,
        points.iter().map(|point| tree.closest_distance(*point)),
    )
}

/// Checks that every vertex of `mesh` lies on the surface.
fn assert_vertices_on(mesh: &TriangleMesh, grid: &SdfGrid, distance: impl Fn(Vec3) -> f32) {
    let off = mesh.positions.iter().map(|p| distance(*p).abs());
    let (_, most) = mean_and_most(grid, off);
    assert!(most < 1e-3, "a vertex is {most} voxels off");
}

/// The way that the tube points.
fn axis() -> Vec3 {
    Vec3::new(0.4, 1.0, 0.25).normalize()
}

/// Points on a circle around the axis, at `along` from the origin.
fn circle(radius: f32, along: f32) -> impl Iterator<Item = Vec3> {
    const POINTS: u16 = 1000;
    let u = axis().any_orthonormal_vector();
    let v = axis().cross(u);
    (0..POINTS).map(move |i| {
        let (sin, cos) = (f32::from(i) * std::f32::consts::TAU / f32::from(POINTS)).sin_cos();
        along * axis() + radius * (cos * u + sin * v)
    })
}

/// The distance to a tilted tube, with radii of 0.3 and 0.5 and a length of 0.8.
fn tube(p: Vec3) -> f32 {
    let along = p.dot(axis());
    let across = (p - along * axis()).length();
    let q = Vec2::new((across - 0.4).abs() - 0.1, along.abs() - 0.4);
    q.max_element().min(0.0) + q.max(Vec2::ZERO).length()
}

/// The curved, sharp edges of a tube are where the usual mesh is worst, and where a cell can miss
/// an edge that passes through its side.
#[test]
fn a_tubes_rims_are_sharp() {
    let grid = grid(0.7);
    let [usual, exact] = meshes(&grid, tube);
    let rims: Vec<Vec3> = [(0.3, 0.4), (0.3, -0.4), (0.5, 0.4), (0.5, -0.4)]
        .into_iter()
        .flat_map(|(radius, along)| circle(radius, along))
        .collect();
    let (before, _) = missed(&usual, &grid, &rims);
    let (mean, most) = missed(&exact, &grid, &rims);
    eprintln!("the rims are missed by {before} voxels, and now by {mean}, at most {most}");
    assert!(
        before > 0.2,
        "{before}: the usual mesh is no longer a comparison"
    );
    assert!(mean < 0.02 && most < 0.1, "{mean}, at most {most}");

    assert_vertices_on(&exact, &grid, tube);
    let (before, _) = faces_off(&usual, &grid, tube);
    let (mean, _) = faces_off(&exact, &grid, tube);
    assert!(mean < 0.25 * before, "{mean} and {before}");
}

/// The rim of a lens is so thin that it often passes through a cell without crossing its sides. A
/// cell beside it then has to place the vertex, or the rim has a notch there.
#[test]
fn a_thin_rim_has_no_notches() {
    // The lens is where two balls overlap.
    let (radius, apart) = (1.0f32, 0.85f32);
    let distance = |p: Vec3| {
        let ball = |side: f32| (p - side * apart * axis()).length() - radius;
        ball(1.0).max(ball(-1.0))
    };
    let grid = grid(0.6);
    let [_, exact] = meshes(&grid, distance);
    let rim: Vec<Vec3> = circle((radius * radius - apart * apart).sqrt(), 0.0).collect();
    let (mean, most) = missed(&exact, &grid, &rim);
    eprintln!("the rim is missed by {mean} voxels, at most {most}");
    assert!(most < 0.1, "{mean}, at most {most}");
    assert_vertices_on(&exact, &grid, distance);
}

/// Where two balls almost touch or just overlap, both pass through the same cells. Triangles must
/// not be stretched between them.
#[test]
fn balls_that_nearly_touch_have_no_spikes() {
    let grid = grid(0.8);
    // In voxels. The grid cannot see a much narrower gap, and joins the balls there.
    for gap in [-0.3, 1.0] {
        let middle = (0.35 + 0.5 * gap * grid.voxel_size) * axis();
        let distance = |p: Vec3| (p - middle).length().min((p + middle).length()) - 0.35;
        let [_, exact] = meshes(&grid, distance);
        let (mean, most) = faces_off(&exact, &grid, distance);
        eprintln!("with a gap of {gap}, faces are off by {mean} voxels, at most {most}");
        assert!(most < 0.1, "{gap}: {mean}, at most {most}");
    }
}

/// The rim of this cone is thinner than a voxel. It used to get a tiny tunnel, where the grid only has
/// solid in two corners across from each other.
#[test]
fn a_thin_rim_has_no_tunnel() {
    let turn = Quat::from_xyzw(-0.072_237_92, 0.485_532_43, 0.064_928_204, 0.868_806_2);
    let (sin, cos) = (0.3 + 0.05 * 7.219_159f32).sin_cos();
    let distance = |p: Vec3| {
        let q = turn * p;
        let across = Vec2::new(q.x, q.z).length();
        (across * cos + (q.y - 11.026_232) * sin).max(-6.843_425_8 - q.y)
    };
    let bounds = Aabb::new(Vec3::splat(-30.0), Vec3::splat(30.0));
    let grid = SdfGrid::fit(&bounds, 96, 4).unwrap();
    let [usual, exact] = meshes(&grid, distance);
    assert_eq!(tunnels(&usual), 1, "the grid alone is no longer wrong");
    assert_eq!(tunnels(&exact), 0);
}

/// How many tunnels go through a mesh that is a single part.
fn tunnels(mesh: &TriangleMesh) -> usize {
    assert_eq!(block_on(MeshCheck::of(mesh)).parts, 1);
    // This is Euler's formula. Each triangle has three edges, and shares each with another.
    (2 + mesh.triangles.len() / 2 - mesh.positions.len()) / 2
}

/// Half the size of the tilted box.
const HALF: Vec3 = Vec3::new(0.5, 0.35, 0.4);

/// A turn after which no face or edge of a box lies along the grid.
fn tilt() -> Quat {
    Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7)
}

/// The distance to a box around the origin that is turned by [`tilt`].
fn tilted_box(p: Vec3) -> f32 {
    let q = (tilt().inverse() * p).abs() - HALF;
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
}

/// On flat faces with straight edges, triangles can lie exactly on the surface.
#[test]
fn a_tilted_box_is_exact() {
    let grid = grid(0.8);
    let [usual, exact] = meshes(&grid, tilted_box);
    let (before, _) = faces_off(&usual, &grid, tilted_box);
    let (mean, _) = faces_off(&exact, &grid, tilted_box);
    eprintln!("faces are off by {before} voxels, and now by {mean}");
    assert!(mean < 1e-3, "{mean}");
    // A few triangles still cut across an edge, where flipping a single edge gains nothing.
    let cut = (exact.iter_triangles())
        .filter(|t| tilted_box(t.centroid()).abs() > 0.02 * grid.voxel_size)
        .count();
    let share = cut as f32 / exact.triangles.len() as f32;
    assert!(share < 2e-3, "{cut} triangles are off");
    let corners: Vec<Vec3> = (0..8)
        .map(|i| {
            let side = |bit: u32| if i >> bit & 1 == 1 { 1.0 } else { -1.0 };
            tilt() * (HALF * Vec3::new(side(0), side(1), side(2)))
        })
        .collect();
    let (_, most) = missed(&exact, &grid, &corners);
    eprintln!("the corners are missed by at most {most} voxels");
    assert!(most < 0.02, "{most}");
}

/// A field that is bent, so that its distances are too short or too long, has the same surface.
#[test]
fn a_bent_field_has_the_same_mesh_vertices() {
    let grid = grid(0.8);
    for bend in [0.3, 3.0] {
        let bent = |p: Vec3| bend * tilted_box(p);
        let [_, exact] = meshes(&grid, bent);
        assert_vertices_on(&exact, &grid, tilted_box);
    }
}

/// The grid can hold a rounder shape than the exact one, when a step has read it between voxels.
/// The exact surface is then outside the grid's, and still has to be found.
#[test]
fn a_grid_that_is_rounded_off_still_gives_sharp_edges() {
    let grid = grid(0.8);
    let round = 1.5 * grid.voxel_size;
    let rounded = |p: Vec3| {
        let q = (tilt().inverse() * p).abs() - (HALF - round);
        q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - round
    };
    let values: Vec<f32> = (grid.indices())
        .map(|voxel| rounded(grid.voxel_center(voxel)))
        .collect();
    let field = Field::new(grid, &values).unwrap();
    let Ok(exact) = block_on(exact_mesh(&field, &mut Formula(tilted_box)));
    assert_vertices_on(&exact, &grid, tilted_box);
    let (mean, _) = faces_off(&exact, &grid, tilted_box);
    assert!(mean < 0.005, "{mean}");
}

/// A script can return any number where it cuts something away. The distance then jumps, and says
/// nothing about how far the cut is.
#[test]
fn a_cut_where_the_distance_jumps_is_found() {
    let grid = grid(0.7);
    let cut = 0.1037;
    for high in [0.1, 1.0, 100.0 * grid.voxel_size] {
        let distance = |p: Vec3| {
            let q = p.abs() - Vec3::splat(0.4);
            let solid = q.max_element().min(0.0) + q.max(Vec3::ZERO).length();
            if p.y > cut { high } else { solid }
        };
        let values: Vec<f32> = (grid.indices())
            .map(|voxel| distance(grid.voxel_center(voxel)))
            .collect();
        let field = Field::new(grid, &values).unwrap();
        let Ok(mesh) = block_on(exact_mesh(&field, &mut Formula(distance)));
        let on_cut = |p: &&Vec3| p.y > 0.0 && p.x.abs().max(p.z.abs()) < 0.35;
        let off = mesh.positions.iter().filter(on_cut);
        let (_, most) = mean_and_most(&grid, off.map(|p| (p.y - cut).abs()));
        assert!(
            most < 0.05,
            "the cut is {most} voxels off with a jump to {high}"
        );
    }
}
