// Covers a model of any shape with six-sided tiles, laid on from three sides.

import distill::pattern::{facing, hexagons};
import distill::script::surface_normal;

// How far the tiles stand out, in model units.
override depth: f32 = 0.03;
// How wide a tile is, in model units.
override size: f32 = 0.3;
// How wide the grooves are, as a fraction of a tile.
override gap: f32 = 0.3;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let w = facing(surface_normal(p));
    let q = p / size;
    let height = w.x * hexagons(q.zy, gap) + w.y * hexagons(q.xz, gap) + w.z * hexagons(q.xy, gap);
    return d - depth * height;
}
