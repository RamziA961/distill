//! Describes a solid as a whole, in numbers: how many pieces it has, which spaces are closed up
//! inside it, what it rests on, and how it changes from bottom to top. y is up.
//!
//! The solid is taken to be the voxels whose centres are inside it, so every result is accurate
//! to about a voxel. The voxels are gathered into runs along x, one layer of the grid at a time,
//! and joining the runs that touch gives the pieces. There are far fewer runs than voxels.

use glam::{DVec3, UVec3, Vec2, Vec3};

use crate::{
    field::Field,
    geometry::Aabb,
    grid::SdfGrid,
    sparse::{BRICK, box_indices},
};

/// How far above its lowest voxel a solid still counts as touching the ground, in voxels. Feet
/// that are meant to be level can end up a voxel apart.
const GROUND_VOXELS: u32 = 2;

/// The fewest voxels that count as a piece. The tip of a thin edge can come out as a few
/// separate voxels, but only because the grid is too coarse for it, so they say nothing about
/// the solid.
const PIECE_VOXELS: u32 = 8;

/// A description of a solid as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// The solid's separate pieces, largest first. Two pieces that touch only along an edge or
    /// at a corner are separate. Pieces of fewer than `PIECE_VOXELS` voxels are left out, unless
    /// there are no larger ones.
    pub pieces: Vec<Piece>,
    /// The spaces inside the solid with no way out, largest first. Spaces of fewer than
    /// `PIECE_VOXELS` voxels are left out. An opening too thin for the grid to show does not
    /// count as a way out.
    pub spaces: Vec<Piece>,
    /// The centre of mass of the largest piece.
    pub center_of_mass: Vec3,
    /// The rectangle around the part of the largest piece that touches the ground.
    pub base: Section,
    /// Cross sections of the whole solid, at heights spread evenly from bottom to top.
    pub levels: Vec<Level>,
}

/// One piece of a solid, or one space inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// The volume, in cubic model units.
    pub volume: f32,
    /// The box around it.
    pub bounds: Aabb,
}

/// A horizontal cut through a solid, at some height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// The height of the cut, which is its y.
    pub height: f32,
    /// The rectangle around the cut.
    pub section: Section,
    /// How many separate parts the cut has. A cut through a body and two arms has three.
    pub parts: usize,
}

/// The rectangle around a flat part of a solid, given by its corners along x and z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub min: Vec2,
    pub max: Vec2,
}

impl Field<'_> {
    /// Describes the solid as a whole, with `levels` cross sections. The result is `None` if
    /// there is no solid.
    pub fn shape(&self, levels: u32) -> Option<Shape> {
        let layers = Layers::of(self, Part::Solid);
        let (lowest, highest) = layers.ends()?;
        let (pieces, largest) = layers.pieces();
        let spaces = Layers::of(self, Part::Empty).closed();
        let ground = largest.first()?.y + GROUND_VOXELS;
        let resting = largest.iter().take_while(|run| run.y < ground);
        let level = |index: u32| {
            // Cut through the middle of each of `levels` equal bands.
            let up = (index as f32 + 0.5) / levels as f32;
            let y = lowest + (up * (highest - lowest + 1) as f32) as u32;
            let runs = layers.layer(y);
            Some(Level {
                height: self.grid.voxel_center(UVec3::new(0, y, 0)).y,
                section: section(&self.grid, runs.iter())?,
                parts: parts(runs),
            })
        };
        Some(Shape {
            pieces,
            spaces,
            center_of_mass: center_of_mass(&self.grid, &largest),
            base: section(&self.grid, resting)?,
            levels: (0..levels).filter_map(level).collect(),
        })
    }
}

/// Which voxels to gather into runs.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// The voxels inside the solid.
    Solid,
    /// The voxels outside the solid, including those in spaces within it.
    Empty,
}

/// Neighbouring voxels along x that are all of the same part, from `first` up to but not
/// including `end`.
#[derive(Clone, Copy, Debug)]
struct Run {
    y: u32,
    z: u32,
    first: u32,
    end: u32,
}

impl Run {
    fn len(self) -> u32 {
        self.end - self.first
    }

    /// The box that the run's voxels fill.
    fn bounds(self, grid: &SdfGrid) -> Aabb {
        let corner = |x, y, z| grid.min + UVec3::new(x, y, z).as_vec3() * grid.voxel_size;
        Aabb::new(
            corner(self.first, self.y, self.z),
            corner(self.end, self.y + 1, self.z + 1),
        )
    }
}

/// How many of the voxels in a cell of [`BRICK`]³ belong to the part.
#[derive(Clone, Copy, PartialEq)]
enum Cell {
    /// All of them.
    Whole,
    /// None of them.
    Without,
    /// Possibly some of them, so each voxel has to be checked.
    Mixed,
}

/// Every run of a part. They are ordered by layer from the lowest, and within a layer by z and
/// then x.
struct Layers {
    grid: SdfGrid,
    runs: Vec<Run>,
    /// Where each layer's runs start in `runs`, followed by where the last layer's runs end.
    starts: Vec<usize>,
}

impl Layers {
    fn of(field: &Field, part: Part) -> Self {
        let solid = part == Part::Solid;
        let grid = field.grid;
        let count = (grid.resolution + BRICK - 1) / BRICK;
        let sparse = field.by_cells();
        let cells: Vec<Cell> = box_indices(count)
            .map(|cell| match sparse {
                Some(sparse) if !sparse.has_brick(cell) => match sparse.far_inside(cell) == solid {
                    true => Cell::Whole,
                    false => Cell::Without,
                },
                _ => Cell::Mixed,
            })
            .collect();

        let mut layers = Self {
            grid,
            runs: Vec::new(),
            starts: vec![0],
        };
        for y in 0..grid.resolution.y {
            for z in 0..grid.resolution.z {
                let row = (y / BRICK * count.x + z / BRICK * count.x * count.y) as usize;
                let mut open: Option<Run> = None;
                for (cell, &kind) in (0..).zip(&cells[row..row + count.x as usize]) {
                    if kind == Cell::Without {
                        layers.runs.extend(open.take());
                        continue;
                    }
                    let first = cell * BRICK;
                    for x in first..(first + BRICK).min(grid.resolution.x) {
                        if kind == Cell::Whole || (field.at(UVec3::new(x, y, z)) < 0.0) == solid {
                            let run = open.get_or_insert(Run {
                                y,
                                z,
                                first: x,
                                end: x,
                            });
                            run.end = x + 1;
                        } else {
                            layers.runs.extend(open.take());
                        }
                    }
                }
                layers.runs.extend(open);
            }
            layers.starts.push(layers.runs.len());
        }
        layers
    }

    fn layer(&self, y: u32) -> &[Run] {
        let y = y as usize;
        &self.runs[self.starts[y]..self.starts[y + 1]]
    }

    /// The lowest and the highest layer that have any runs.
    fn ends(&self) -> Option<(u32, u32)> {
        Some((self.runs.first()?.y, self.runs.last()?.y))
    }

    /// The solid's pieces, largest first, and the runs of the largest, in their usual order.
    fn pieces(&self) -> (Vec<Piece>, Vec<Run>) {
        let (mut pieces, roots) = self.groups();
        pieces.truncate(self.not_crumbs(&pieces).max(1));

        let largest = pieces.first().map(|&(root, _)| root);
        let runs = roots.iter().zip(&self.runs);
        (
            pieces.iter().map(|&(_, piece)| piece).collect(),
            runs.filter(|&(&root, _)| Some(root) == largest)
                .map(|(_, &run)| run)
                .collect(),
        )
    }

    /// The groups of runs that do not reach the grid's edge, largest first.
    fn closed(&self) -> Vec<Piece> {
        let (mut groups, _) = self.groups();
        groups.truncate(self.not_crumbs(&groups));
        // Allows half a voxel for rounding.
        let grid = self.grid.bounds();
        let near = 0.5 * self.grid.voxel_size;
        let (min, max) = (grid.min + near, grid.max - near);
        (groups.into_iter().map(|(_, group)| group))
            .filter(|group| group.bounds.min.cmpgt(min).all() && group.bounds.max.cmplt(max).all())
            .collect()
    }

    /// How many of `groups` are large enough to say something about the solid. `groups` must be
    /// ordered largest first.
    fn not_crumbs(&self, groups: &[(usize, Piece)]) -> usize {
        // Allows half a voxel for rounding.
        let least = (PIECE_VOXELS as f32 - 0.5) * self.grid.voxel_size.powi(3);
        groups.partition_point(|(_, group)| group.volume > least)
    }

    /// Groups the runs that touch. Returns the groups, largest first, each with the run that
    /// identifies it, and then the identifying run of each run's group.
    fn groups(&self) -> (Vec<(usize, Piece)>, Vec<usize>) {
        let mut groups = Groups::new(self.runs.len());
        for y in 0..self.grid.resolution.y as usize {
            let layer = self.starts[y]..self.starts[y + 1];
            let runs = &self.runs[layer.clone()];
            join_rows(runs, |a, b| {
                groups.join(layer.start + a, layer.start + b);
            });
            if y > 0 {
                let below = self.starts[y - 1]..self.starts[y];
                touching(&self.runs[below.clone()], runs, 0, |a, b| {
                    groups.join(below.start + a, layer.start + b);
                });
            }
        }

        let voxel = self.grid.voxel_size.powi(3);
        let roots: Vec<usize> = (0..self.runs.len()).map(|run| groups.root(run)).collect();
        // One entry for each run, filled in only for the runs that identify a group.
        let mut pieces = vec![None::<(usize, Piece)>; self.runs.len()];
        for (&root, run) in roots.iter().zip(&self.runs) {
            let nothing = Piece {
                volume: 0.0,
                bounds: Aabb::EMPTY,
            };
            let (_, piece) = pieces[root].get_or_insert((root, nothing));
            piece.volume += run.len() as f32 * voxel;
            piece.bounds = piece.bounds.union(run.bounds(&self.grid));
        }
        let mut pieces: Vec<_> = pieces.into_iter().flatten().collect();
        pieces.sort_by(|(_, a), (_, b)| b.volume.total_cmp(&a.volume));
        (pieces, roots)
    }
}

/// Things joined into groups. Each group is identified by one of its members.
struct Groups(Vec<usize>);

impl Groups {
    fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    fn root(&mut self, mut index: usize) -> usize {
        while self.0[index] != index {
            // Point halfway up the chain, so that the next search is shorter.
            self.0[index] = self.0[self.0[index]];
            index = self.0[index];
        }
        index
    }

    /// Joins the groups of `a` and `b`, and returns whether they were separate.
    fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b);
        a != b
    }
}

/// Calls `pair` for each two runs that touch side by side, with their positions in `a` and `b`.
/// The run in `b` must be `across` rows further along z and overlap the other along x. Both
/// lists must be ordered by z and then x.
fn touching(a: &[Run], b: &[Run], across: u32, mut pair: impl FnMut(usize, usize)) {
    let (mut i, mut j) = (0, 0);
    while let (Some(one), Some(other)) = (a.get(i), b.get(j)) {
        let row = one.z + across;
        if row == other.z && one.first < other.end && other.first < one.end {
            pair(i, j);
        }
        // Move past whichever run ends first, as nothing later in the other list can touch it.
        if (row, one.end) <= (other.z, other.end) {
            i += 1;
        } else {
            j += 1;
        }
    }
}

/// Calls `pair` for each two runs of a layer that touch side by side, with their positions in
/// `layer`.
fn join_rows(layer: &[Run], pair: impl FnMut(usize, usize)) {
    touching(layer, layer, 1, pair);
}

/// How many separate parts a layer has.
fn parts(layer: &[Run]) -> usize {
    let mut groups = Groups::new(layer.len());
    let mut parts = layer.len();
    join_rows(layer, |a, b| {
        parts -= usize::from(groups.join(a, b));
    });
    parts
}

/// The average position of all the voxels in `runs`.
fn center_of_mass(grid: &SdfGrid, runs: &[Run]) -> Vec3 {
    let mut moment = DVec3::ZERO;
    let mut count = 0.0;
    for run in runs {
        let voxels = f64::from(run.len());
        moment += run.bounds(grid).center().as_dvec3() * voxels;
        count += voxels;
    }
    (moment / count).as_vec3()
}

/// The rectangle around `runs` seen from above, or `None` if there are no runs.
fn section<'a>(grid: &SdfGrid, runs: impl Iterator<Item = &'a Run>) -> Option<Section> {
    let bounds = runs.map(|run| run.bounds(grid)).reduce(Aabb::union)?;
    Some(Section {
        min: Vec2::new(bounds.min.x, bounds.min.z),
        max: Vec2::new(bounds.max.x, bounds.max.z),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sparse::SparseField;

    const LEVELS: u32 = 8;

    fn cuboid(p: Vec3, center: Vec3, half: Vec3) -> f32 {
        let q = (p - center).abs() - half;
        q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
    }

    /// The shape of the solid that `sdf` describes, on a grid from -2 to 2. This also checks
    /// that a dense and a sparse field give the same shape.
    fn shape(sdf: impl Fn(Vec3) -> f32) -> Option<Shape> {
        let grid = SdfGrid {
            min: Vec3::splat(-2.0),
            voxel_size: 0.05,
            resolution: UVec3::splat(80),
        };
        let values: Vec<f32> = grid
            .indices()
            .map(|index| sdf(grid.voxel_center(index)))
            .collect();
        let field = Field::new(grid, &values).unwrap();
        let shape = field.shape(LEVELS);
        let sparse = SparseField::from_dense(&field);
        assert_eq!(Field::sparse(&sparse).shape(LEVELS), shape);
        shape
    }

    fn assert_near(a: f32, b: f32, within: f32) {
        assert!((a - b).abs() <= within, "{a} is not {b}");
    }

    #[test]
    fn a_box_rests_on_all_of_its_underside() {
        let half = Vec3::new(0.5, 1.0, 0.25);
        let shape = shape(|p| cuboid(p, Vec3::ZERO, half)).unwrap();
        assert_eq!(shape.pieces.len(), 1);
        assert_near(shape.pieces[0].volume, 1.0, 0.01);
        assert!(shape.center_of_mass.length() < 1e-3);
        assert!(shape.base.max.abs_diff_eq(Vec2::new(0.5, 0.25), 0.01));
        assert_eq!(shape.levels.len(), LEVELS as usize);
        for level in &shape.levels {
            assert_eq!(level.parts, 1);
            assert!(level.section.max.abs_diff_eq(Vec2::new(0.5, 0.25), 0.01));
        }
    }

    #[test]
    fn parts_that_do_not_touch_are_pieces() {
        let ball = |p: Vec3, x: f32, radius: f32| (p - Vec3::X * x).length() - radius;
        let two = shape(|p| ball(p, -1.0, 0.5).min(ball(p, 0.8, 0.8))).unwrap();
        assert_eq!(two.pieces.len(), 2);
        // The largest piece comes first.
        assert_near(two.pieces[0].bounds.center().x, 0.8, 0.05);
        assert_near(two.pieces[1].bounds.extent().y, 1.0, 0.1);

        let joined = shape(|p| ball(p, -0.4, 0.5).min(ball(p, 0.8, 0.8))).unwrap();
        assert_eq!(joined.pieces.len(), 1);
    }

    /// The voxels are 0.05 wide.
    #[test]
    fn crumbs_are_not_pieces_but_specks_are() {
        let with_speck = |half: f32| {
            let speck = Vec3::splat(1.025);
            shape(|p| (p.length() - 0.8).min(cuboid(p, speck, Vec3::splat(half)))).unwrap()
        };
        assert_eq!(with_speck(0.03).pieces.len(), 1);
        assert_eq!(with_speck(0.08).pieces.len(), 2);
        // A small piece counts when it is the only one.
        let alone = shape(|p| cuboid(p, Vec3::splat(0.025), Vec3::splat(0.02))).unwrap();
        assert_eq!(alone.pieces.len(), 1);
    }

    #[test]
    fn a_thin_slanted_plate_is_one_piece() {
        let slant = Vec3::new(1.0, 0.8, 0.6).normalize();
        let plate = |p: Vec3| (p.dot(slant).abs() - 0.05).max(p.length() - 1.2);
        assert_eq!(shape(plate).unwrap().pieces.len(), 1);
    }

    #[test]
    fn a_slanted_gap_of_a_voxel_parts_two_pieces() {
        let slant = Vec3::new(1.0, 0.8, 0.6).normalize();
        let halves = |p: Vec3| (p.length() - 1.2).max(0.025 - p.dot(slant).abs());
        assert_eq!(shape(halves).unwrap().pieces.len(), 2);
    }

    /// The solid is lopsided along every axis.
    #[test]
    fn the_center_of_mass_weighs_every_part() {
        let (a, b) = (Vec3::new(-0.5, -0.5, -0.25), Vec3::new(0.5, -0.25, 0.25));
        let (wide, small) = (Vec3::new(0.5, 0.5, 0.75), Vec3::new(0.5, 0.25, 0.25));
        let both = shape(|p| cuboid(p, a, wide).min(cuboid(p, b, small))).unwrap();
        let (m, n) = (wide.element_product(), small.element_product());
        let expected = (a * m + b * n) / (m + n);
        assert_eq!(both.pieces.len(), 1);
        assert!(
            both.center_of_mass.abs_diff_eq(expected, 2e-3),
            "{}",
            both.center_of_mass
        );
    }

    /// A ring's runs part and meet again, so they are only one piece if they are joined across
    /// the ring.
    #[test]
    fn a_standing_ring_is_one_piece_with_two_sides() {
        let ring = |p: Vec3| Vec2::new(p.truncate().length() - 1.2, p.z).length() - 0.3;
        let shape = shape(ring).unwrap();
        assert_eq!(shape.pieces.len(), 1);
        let parts: Vec<_> = shape.levels.iter().map(|level| level.parts).collect();
        assert_eq!((parts[0], parts[4], parts[7]), (1, 2, 1), "{parts:?}");
    }

    /// Feet whose heights differ by a voxel all count as resting on the ground.
    #[test]
    fn a_table_rests_on_every_leg() {
        let table = shape(|p| {
            let leg = Vec3::new(p.x.abs(), p.y, p.z.abs());
            let short = if p.x > 0.0 && p.z > 0.0 { 0.05 } else { 0.0 };
            let top = cuboid(p, Vec3::Y * 0.5, Vec3::new(1.0, 0.1, 1.0));
            let legs = Vec3::new(0.9, short, 0.9);
            top.min(cuboid(leg, legs, Vec3::new(0.1, 0.5, 0.1)))
        })
        .unwrap();
        assert_eq!(table.levels[0].parts, 4);
        assert!(table.base.min.abs_diff_eq(Vec2::splat(-1.0), 0.01));
        assert!(table.base.max.abs_diff_eq(Vec2::splat(1.0), 0.01));
    }

    /// A speck below a model is a piece, but the model does not rest on it.
    #[test]
    fn a_speck_does_not_move_the_base() {
        let half = Vec3::new(0.5, 0.5, 0.5);
        let speck = Vec3::new(1.2, -1.2, 0.0);
        let shape = shape(|p| cuboid(p, Vec3::ZERO, half).min((p - speck).length() - 0.1)).unwrap();
        assert_eq!(shape.pieces.len(), 2);
        assert!(shape.center_of_mass.length() < 1e-3);
        assert!(shape.base.max.abs_diff_eq(Vec2::splat(0.5), 0.01));
    }

    #[test]
    fn a_space_with_no_way_out_is_closed() {
        let shell = |p: Vec3| (p.length() - 0.8).abs() - 0.1;
        let closed = shape(shell).unwrap();
        assert_eq!(closed.pieces.len(), 1);
        assert_eq!(closed.spaces.len(), 1);
        let ball = 4.0 / 3.0 * std::f32::consts::PI * 0.7_f32.powi(3);
        assert_near(closed.spaces[0].volume, ball, 0.03 * ball);
        assert_near(closed.spaces[0].bounds.extent().y, 1.4, 0.1);

        let drill = |p: Vec3| 0.12 - Vec2::new(p.x, p.z).length();
        let drained = shape(|p| shell(p).max(drill(p).min(p.y + 0.1))).unwrap();
        assert_eq!(drained.spaces, []);
    }

    /// A ball with nothing around it has no spaces, and a block with two holes inside has two.
    #[test]
    fn only_spaces_inside_are_told_of_the_largest_first() {
        assert_eq!(shape(|p| p.length() - 0.8).unwrap().spaces, []);
        let hole = |p: Vec3, x: f32, radius: f32| radius - (p - Vec3::X * x).length();
        let block = |p: Vec3| cuboid(p, Vec3::ZERO, Vec3::new(1.5, 0.8, 0.8));
        let two = shape(|p| block(p).max(hole(p, -0.8, 0.3)).max(hole(p, 0.6, 0.5))).unwrap();
        let middles: Vec<_> = (two.spaces.iter())
            .map(|space| space.bounds.center().x)
            .collect();
        assert_eq!(middles.len(), 2);
        assert_near(middles[0], 0.6, 0.05);
        assert_near(middles[1], -0.8, 0.05);
    }

    #[test]
    fn nothing_has_no_shape() {
        assert_eq!(shape(|_| 1.0), None);
    }
}
