//! Finds where the surface crosses the edges of the cells that it passes through.

use glam::{UVec3, Vec3};

use crate::{
    Distances, SdfGrid,
    distances::Probe,
    surface_nets::{
        cell_map::CellMap,
        sheets::{CELL_EDGES, Sheet},
    },
};

/// The most times that the place of a crossing is guessed. Three or four are enough for most. Where
/// the distance jumps, it says little about how far the crossing is, and it takes many more.
const GUESSES: usize = 28;

/// How closely a crossing has to be known, in voxels.
const CLOSE: f32 = 1e-4;

/// A plane that touches the surface.
#[derive(Clone, Copy, Debug)]
pub(super) struct Plane {
    pub point: Vec3,
    /// Which way the surface faces there. Its length is 1.
    pub normal: Vec3,
}

/// The crossings of all sheets.
pub(super) struct Crossings {
    /// One for each crossed edge. The cells around an edge share its crossing.
    planes: Vec<Plane>,
    /// For each sheet in turn, the positions in `planes` of its crossings.
    of_sheets: Vec<u32>,
    /// Where each sheet starts in `of_sheets`, and then where the last one ends.
    starts: Vec<usize>,
}

impl Crossings {
    /// Finds the crossings of `sheets`, which are cells of `grid`.
    pub async fn find<S: Distances>(
        grid: &SdfGrid,
        sheets: &[Sheet],
        probe: &mut Probe<'_, S>,
    ) -> Result<Self, S::Error> {
        let corners = Corners::measure(grid, sheets, probe).await?;
        let mut edges: [CellMap; 3] = std::array::from_fn(|_| CellMap::new(grid.resolution));
        let mut stretches = Vec::new();
        let mut of_sheets = Vec::new();
        let mut starts = vec![0];
        for sheet in sheets {
            for (edge, ends) in CELL_EDGES.into_iter().enumerate() {
                // The grid rounds sharp edges off when a step reads it between voxels. The exact
                // surface can then cross more edges than the grid's, and all of them count.
                if sheet.is_of_other(edge) {
                    continue;
                }
                let [start, end] = [ends.0, ends.1].map(|end| corners.at(sheet.corner(end)));
                if (start.distance < 0.0) == (end.distance < 0.0) {
                    continue;
                }
                // The edges are listed by axis, four for each.
                let along = &mut edges[edge / 4];
                let cell = sheet.corner(ends.0);
                let number = along.get(cell).unwrap_or_else(|| {
                    let number = stretches.len() as u32;
                    along.insert(cell, number);
                    stretches.push(Stretch::between(start, end));
                    number
                });
                of_sheets.push(number);
            }
            starts.push(of_sheets.len());
        }
        let points = narrow_down(stretches, probe).await?;
        let slopes = probe.slopes(&points).await?;
        let planes = (points.into_iter().zip(slopes))
            .map(|(point, slope)| Plane {
                point,
                normal: slope.normalize_or_zero(),
            })
            .collect();
        Ok(Self {
            planes,
            of_sheets,
            starts,
        })
    }

    /// The crossings of the sheet with this position, relative to `low`, the lowest corner of its
    /// cell, and in voxels.
    pub fn of_sheet(&self, sheet: usize, low: Vec3, voxel: f32) -> Vec<Plane> {
        (self.of_sheets[self.starts[sheet]..self.starts[sheet + 1]].iter())
            .map(|&crossing| {
                let Plane { point, normal } = self.planes[crossing as usize];
                let point = (point - low) / voxel;
                Plane { point, normal }
            })
            .collect()
    }
}

/// A point, and the distance there.
#[derive(Clone, Copy)]
struct Measured {
    point: Vec3,
    distance: f32,
}

/// The exact distance at the corners of all cells with a sheet. Cells share most of their corners.
struct Corners {
    numbers: CellMap,
    measured: Vec<Measured>,
}

impl Corners {
    async fn measure<S: Distances>(
        grid: &SdfGrid,
        sheets: &[Sheet],
        probe: &mut Probe<'_, S>,
    ) -> Result<Self, S::Error> {
        let mut numbers = CellMap::new(grid.resolution);
        let mut points = Vec::new();
        for corner in sheets.iter().flat_map(|s| (0..8).map(|i| s.corner(i))) {
            if numbers.get(corner).is_none() {
                numbers.insert(corner, points.len() as u32);
                points.push(grid.voxel_center(corner));
            }
        }
        let distances = probe.distances(&points).await?;
        let measured = (points.into_iter().zip(distances))
            .map(|(point, distance)| Measured { point, distance })
            .collect();
        Ok(Self { numbers, measured })
    }

    fn at(&self, corner: UVec3) -> Measured {
        let number = self.numbers.get(corner);
        self.measured[number.expect("the corners of every sheet are measured") as usize]
    }
}

/// A part of an edge that the surface crosses.
struct Stretch {
    solid: Measured,
    air: Measured,
    /// Whether the last guess was in the solid.
    was_solid: Option<bool>,
}

impl Stretch {
    fn between(one: Measured, other: Measured) -> Self {
        let (solid, air) = match one.distance < 0.0 {
            true => (one, other),
            false => (other, one),
        };
        Self {
            solid,
            air,
            was_solid: None,
        }
    }

    fn length(&self) -> f32 {
        self.solid.point.distance(self.air.point)
    }

    /// Where the distance is 0 if it changes evenly between the ends.
    fn guess(&self) -> Vec3 {
        let (solid, air) = (self.solid.distance, self.air.distance);
        self.solid.point.lerp(self.air.point, solid / (solid - air))
    }

    /// Moves one of the ends to `guess`. If the same end moves twice, the other one counts for
    /// half as much from then on, which pulls the next guess towards it. Without this, that end
    /// could stay where it is for good. This is known as the Illinois method.
    fn narrow(&mut self, guess: Measured) {
        let is_solid = guess.distance < 0.0;
        let (moved, other) = match is_solid {
            true => (&mut self.solid, &mut self.air),
            false => (&mut self.air, &mut self.solid),
        };
        *moved = guess;
        if self.was_solid == Some(is_solid) {
            other.distance *= 0.5;
        }
        self.was_solid = Some(is_solid);
    }
}

/// Finds the crossing in each of `stretches`.
async fn narrow_down<S: Distances>(
    mut stretches: Vec<Stretch>,
    probe: &mut Probe<'_, S>,
) -> Result<Vec<Vec3>, S::Error> {
    let close = CLOSE * probe.voxel();
    let mut crossings: Vec<Vec3> = stretches.iter().map(Stretch::guess).collect();
    // The positions of those that are not known closely enough yet.
    let mut open: Vec<usize> = (0..stretches.len()).collect();
    for _ in 0..GUESSES {
        if open.is_empty() {
            break;
        }
        let guesses: Vec<Vec3> = open.iter().map(|&i| crossings[i]).collect();
        let mut distances = probe.distances(&guesses).await?.into_iter();
        open.retain(|&i| {
            let distance = distances.next().expect("each point has a distance");
            if distance.abs() < close {
                return false;
            }
            let stretch = &mut stretches[i];
            stretch.narrow(Measured {
                point: crossings[i],
                distance,
            });
            crossings[i] = stretch.guess();
            stretch.length() >= close
        });
    }
    Ok(crossings)
}
