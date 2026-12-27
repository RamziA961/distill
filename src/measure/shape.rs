//! Describes the solid as a whole, by converting [`Shape`] from `distill_core` to that of the
//! control server.

use distill_core::{Field, Section};
use distill_protocol::{Base, LEVELS, Level, PIECES_TOLD, Piece, Shape};

/// The shape of the solid in `field`. If there is no solid, it has no pieces.
pub(super) fn shape(field: &Field) -> Shape {
    let Some(shape) = field.shape(LEVELS) else {
        return Shape::default();
    };
    let decimals = decimals(field.grid.voxel_size);
    let place = |along: f32| rounded(along, decimals);
    let corners = |section: &Section| {
        (
            section.min.to_array().map(place),
            section.max.to_array().map(place),
        )
    };
    let told = |pieces: &[distill_core::Piece]| {
        (pieces.iter().take(PIECES_TOLD))
            .map(|piece| Piece {
                min: piece.bounds.min.to_array().map(place),
                max: piece.bounds.max.to_array().map(place),
                volume: four_figures(piece.volume),
            })
            .collect()
    };
    let (min, max) = corners(&shape.base);
    Shape {
        piece_count: shape.pieces.len(),
        pieces: told(&shape.pieces),
        space_count: shape.spaces.len(),
        spaces: told(&shape.spaces),
        center_of_mass: Some(shape.center_of_mass.to_array().map(place)),
        base: Some(Base { min, max }),
        levels: (shape.levels.iter())
            .map(|level| {
                let (min, max) = corners(&level.section);
                Level {
                    y: place(level.height),
                    min,
                    max,
                    parts: level.parts,
                }
            })
            .collect(),
    }
}

/// The number of decimals needed to distinguish places that are a tenth of a voxel apart. Places
/// are not more accurate than that, and this is much shorter to read than all the digits of a
/// float.
fn decimals(voxel_size: f32) -> usize {
    (1.0 - voxel_size.log10()).ceil().max(0.0) as usize
}

fn rounded(value: f32, decimals: usize) -> f64 {
    let rounded = format!("{value:.decimals$}")
        .parse()
        .unwrap_or(f64::from(value));
    // Avoid a negative zero.
    rounded + 0.0
}

fn four_figures(value: f32) -> f64 {
    format!("{value:.3e}").parse().unwrap_or(f64::from(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_keep_a_tenth_of_a_voxel_wherever_they_are() {
        assert_eq!(rounded(40.800_003, decimals(0.159)), 40.8);
        assert_eq!(rounded(1_234.6, decimals(0.1)), 1234.6);
        assert_eq!(rounded(0.012_345_6, decimals(0.000_283)), 0.01235);
        assert_eq!(rounded(1_234.6, decimals(20.0)), 1235.0);
        assert!(rounded(-1e-9, 3).is_sign_positive());
    }

    #[test]
    fn volumes_keep_four_figures() {
        assert_eq!(four_figures(84_166.2), 84170.0);
        assert_eq!(four_figures(0.0), 0.0);
    }
}
