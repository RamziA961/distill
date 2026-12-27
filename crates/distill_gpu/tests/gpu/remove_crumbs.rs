//! Tests removing crumbs. The pieces are compared with those that `distill_core` finds on the
//! CPU, and the values with a field that never had the crumbs.

use distill_core::{Aabb, Field, SdfGrid, Shape, SparseField};
use distill_gpu::{Band, RemoveCrumbs, TrueDistances};
use glam::Vec3;

use super::{script_then, voxels};

fn grid(resolution: u32) -> SdfGrid {
    let bounds = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
    SdfGrid::fit(&bounds, resolution, 4).unwrap()
}

/// The field that `script` makes on `grid`, before and after removing crumbs. Both have bricks as
/// far out as `band`.
fn before_and_after(grid: &SdfGrid, script: &str, band: Band) -> [SparseField; 2] {
    removing(0.01, grid, script, band)
}

/// The same as [`before_and_after`], but removes pieces smaller than the share `least` of the
/// largest one.
fn removing(least: f32, grid: &SdfGrid, script: &str, band: Band) -> [SparseField; 2] {
    let script = format!(
        "import distill::sdf::{{box, sphere}};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {{ {script} }}"
    );
    script_then(
        grid,
        &script,
        [band, band],
        |device, runner, input, output| {
            let distances = TrueDistances::new(device, runner).unwrap_or_else(|e| panic!("{e}"));
            let crumbs = RemoveCrumbs::new(device, runner).unwrap_or_else(|e| panic!("{e}"));
            crumbs.work(device, runner, &distances, least, input, output)
        },
    )
}

fn shape(field: &SparseField) -> Shape {
    Field::sparse(field).shape(1).unwrap()
}

/// Checks that exactly the pieces smaller than a hundredth of the largest are removed, and that
/// the others do not change. Returns how many pieces there were before and after.
fn check(grid: &SdfGrid, script: &str) -> (usize, usize) {
    let [before, after] = before_and_after(grid, script, Band::SURFACE);
    let (was, is) = (shape(&before).pieces, shape(&after).pieces);
    let least = 0.01 * was[0].volume;
    let kept: Vec<_> = was
        .iter()
        .filter(|piece| piece.volume >= least)
        .copied()
        .collect();
    assert_eq!(is, kept);
    // `shape` leaves out the very smallest pieces, so count the voxels too.
    let inside = |field: &SparseField| {
        let field = Field::sparse(field);
        voxels(grid).filter(|v| field.at(*v) < 0.0).count() as f32
    };
    let voxel = grid.voxel_size.powi(3);
    let held: f32 = kept.iter().map(|piece| piece.volume / voxel).sum();
    assert!(
        (inside(&after) - held).abs() <= 1.0 + 1e-3 * held,
        "{} is not {held}",
        inside(&after)
    );
    (was.len(), is.len())
}

#[test]
fn only_pieces_far_smaller_than_the_largest_are_loose() {
    let balls = "let small = sphere(p - vec3<f32>(0.75, 0.75, 0.75), 0.08);
         let speck = sphere(p + vec3<f32>(0.8, 0.0, 0.8), 0.02);
         let smaller = sphere(p - vec3<f32>(0.75, -0.75, 0.0), 0.2);
         return min(min(sphere(p, 0.6), smaller), min(small, speck));";
    // The small ball has 0.0024 of the largest one's volume, and the smaller one 0.037.
    assert_eq!(check(&grid(128), balls), (4, 2));
}

/// Large pieces can be removed too, and leave no trace even where they were thickest.
#[test]
fn the_share_decides_which_pieces_stay() {
    let grid = grid(128);
    let ball = "sphere(p + vec3<f32>(0.5, 0.0, 0.0), 0.45)";
    // These have 0.47 and 0.09 of the ball's volume.
    let all = format!(
        "let half = sphere(p - vec3<f32>(0.5, 0.4, 0.0), 0.35);
         let tenth = sphere(p - vec3<f32>(0.5, -0.5, 0.0), 0.2);
         return min({ball}, min(half, tenth));"
    );
    for (least, left) in [(0.0, 3), (0.05, 3), (0.2, 2), (1.0, 1)] {
        let [before, after] = removing(least, &grid, &all, Band::EVERYWHERE);
        assert_eq!(shape(&after).pieces.len(), left, "{least}");
        if left == 3 {
            let (before, after) = (Field::sparse(&before), Field::sparse(&after));
            assert!(
                voxels(&grid).all(|v| before.at(v) == after.at(v)),
                "{least}"
            );
        }
        if left == 1 {
            let after = Field::sparse(&after);
            for v in voxels(&grid) {
                let p = grid.voxel_center(v);
                let alone = (p + Vec3::X * 0.5).length() - 0.45;
                let off = (after.at(v) - alone).abs() / grid.voxel_size;
                assert!(off < 0.5, "{off} voxels off at {p}");
            }
        }
    }
}

/// A thin coil of 40 turns is one piece, however long it is. The crumb inside it is another.
#[test]
fn a_long_strand_is_one_piece() {
    let coil = "let turn = 6.2831853;
         let pitch = 0.045;
         let angle = atan2(p.z, p.x) / turn;
         let up = p.y - pitch * (round(p.y / pitch - angle) + angle);
         let coil = max(length(vec2<f32>(length(p.xz) - 0.8, up)) - 0.012, abs(p.y) - 0.9);
         let crumb = sphere(p - vec3<f32>(0.6, 0.0, 0.0), 0.02);
         return min(coil, crumb);";
    assert_eq!(check(&grid(300), coil), (2, 1));
}

/// A plate that spans many bricks, among hundreds of crumbs.
#[test]
fn pieces_are_told_apart_across_bricks() {
    let field = "let q = p - round(p / 0.25) * 0.25;
         let crumbs = max(length(q) - 0.03, box(p, vec3<f32>(0.9)));
         let plate = box(p - vec3<f32>(0.0, 0.06, 0.0), vec3<f32>(0.9, 0.01, 0.9));
         return min(plate, crumbs);";
    let (was, is) = check(&grid(200), field);
    assert!(was > 200 && is == 1, "{was} to {is}");
}

/// Once the crumb is gone, the field is the distance to the ball alone. Away from the crumb it is
/// exactly what it was.
#[test]
fn the_field_is_as_if_the_piece_was_never_there() {
    let grid = grid(128);
    let band = Band {
        inside: 3.0,
        outside: 24.0,
    };
    let crumb = Vec3::new(0.62, 0.3, 0.0);
    let script = "return min(sphere(p, 0.5), sphere(p - vec3<f32>(0.62, 0.3, 0.0), 0.04));";
    let [before, after] = before_and_after(&grid, script, band);
    let (before, after) = (Field::sparse(&before), Field::sparse(&after));
    let mut mended = 0;
    for voxel in voxels(&grid) {
        let p = grid.voxel_center(voxel);
        let ball = p.length() - 0.5;
        let away = (p - crumb).length() - 0.04;
        if ball < -2.0 * grid.voxel_size || ball > 20.0 * grid.voxel_size {
            continue;
        }
        let value = after.at(voxel);
        if away > ball + 0.25 {
            assert_eq!(value, before.at(voxel), "at {p}");
        }
        assert!(
            (value - ball).abs() < 0.25 * grid.voxel_size,
            "at {p}: {value}, not {ball}"
        );
        mended += usize::from(away < ball);
    }
    assert!(mended > 1000, "{mended}");
}

/// If there are no crumbs, nothing changes.
#[test]
fn one_piece_stays_as_it_is() {
    let grid = grid(96);
    let [before, after] = before_and_after(
        &grid,
        "return box(p, vec3<f32>(0.6, 0.3, 0.7));",
        Band::SURFACE,
    );
    let (before, after) = (Field::sparse(&before), Field::sparse(&after));
    assert!(voxels(&grid).all(|v| before.at(v) == after.at(v)));
}

/// Dozens of specks of one voxel in each brick are all removed. A wall that stays passes through the
/// same bricks without touching them.
#[test]
fn any_amount_of_dust_in_a_brick_goes() {
    let grid = grid(128);
    let first = grid.voxel_center(glam::UVec3::ZERO);
    let field = format!(
        "let voxel = {};
         let at = round((p - vec3<f32>({}, {}, {})) / voxel);
         let even = all(at == 2.0 * floor(at / 2.0));
         let layer = at.z - 8.0 * floor(at.z / 8.0);
         let within = all(abs(p) < vec3<f32>(0.6));
         let speck = even && layer < 5.0 && within && p.y > 0.0;
         let wall = within && (layer == 6.0 || p.y < -0.3);
         return select(0.5, -0.5, speck || wall) * voxel;",
        grid.voxel_size, first.x, first.y, first.z,
    );
    let [before, after] = before_and_after(&grid, &field, Band::SURFACE);
    let count = |field: &SparseField| {
        let field = Field::sparse(field);
        let inside = |v: &glam::UVec3| field.at(*v) < 0.0;
        let is_dust = |v: &glam::UVec3| v.z % 8 < 5 && grid.voxel_center(*v).y > 0.0;
        let (dust, kept): (Vec<_>, Vec<_>) = voxels(&grid).filter(inside).partition(is_dust);
        (dust.len(), kept.len())
    };
    let ((dust, kept), after_counts) = (count(&before), count(&after));
    assert!(dust > 5_000, "{dust}");
    assert_eq!(after_counts, (0, kept));
}

/// Crumbs that lie one to three voxels from a thin strand and from the edge of a box leave no
/// trace in the field.
#[test]
fn a_crumb_right_by_an_edge_leaves_no_trace() {
    let grid = grid(128);
    let voxel = grid.voxel_size;
    let band = Band {
        inside: 3.0,
        outside: 12.0,
    };
    let kept = "min(box(p, vec3<f32>(0.4)), length(p.xz - vec2<f32>(0.7, 0.0)) - 0.05)";
    let kept = format!("max({kept}, abs(p.y) - 0.8)");
    for gap in [1.5, 2.0, 3.0] {
        let r = 2.5 * voxel;
        let by_edge = 0.4 + (gap * voxel + r) * std::f32::consts::FRAC_1_SQRT_2;
        let by_strand = 0.75 + gap * voxel + r;
        let crumbs = format!(
            "min(sphere(p - vec3<f32>({by_edge}, {by_edge}, 0.1), {r}),
                 sphere(p - vec3<f32>({by_strand}, 0.3, 0.0), {r}))"
        );
        let [_, after] = before_and_after(&grid, &format!("return min({kept}, {crumbs});"), band);
        let [alone, _] = before_and_after(&grid, &format!("return {kept};"), band);
        let (after, alone) = (Field::sparse(&after), Field::sparse(&alone));
        // The grid rounds the box's edge off slightly, so it is found up to a voxel too far away.
        let (mut low, mut high) = (0.0_f32, 0.0_f32);
        for v in voxels(&grid) {
            let p = grid.voxel_center(v);
            let near = [
                Vec3::new(by_edge, by_edge, 0.1),
                Vec3::new(by_strand, 0.3, 0.0),
            ]
            .into_iter()
            .any(|c| (p - c).length() < r + 4.0 * voxel);
            let off = (after.at(v) - alone.at(v)) / voxel;
            if near && alone.at(v) > 0.0 {
                (low, high) = (low.min(off), high.max(off));
            }
        }
        assert!(
            low > -0.1 && high < 1.0,
            "gap {gap}: {low} to {high} voxels"
        );
    }
}

/// A box or a ball around `at`. `size` is half a box's size, or a ball's radius.
#[derive(Clone, Copy)]
struct Part {
    is_box: bool,
    at: Vec3,
    size: Vec3,
}

impl Part {
    fn distance(&self, p: Vec3) -> f32 {
        let q = p - self.at;
        if !self.is_box {
            return q.length() - self.size.x;
        }
        let q = q.abs() - self.size;
        q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
    }

    fn script(&self) -> String {
        let [x, y, z] = self.at.to_array();
        let [a, b, c] = self.size.to_array();
        if self.is_box {
            format!("box(p - vec3<f32>({x}, {y}, {z}), vec3<f32>({a}, {b}, {c}))")
        } else {
            format!("sphere(p - vec3<f32>({x}, {y}, {z}), {a})")
        }
    }
}

/// Crumbs near random shapes leave no trace either. Each shape is made of overlapping boxes and
/// balls, so that the right distance can be worked out exactly.
#[test]
fn crumbs_about_any_shape_leave_no_trace() {
    let grid = grid(128);
    let voxel = grid.voxel_size;
    let band = Band {
        inside: 3.0,
        outside: 12.0,
    };
    let mut seed = 1_u32;
    let mut random = |low: f32, high: f32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        low + (high - low) * (seed as f32 / u32::MAX as f32)
    };
    for shape in 0..6 {
        let mut place = |far: f32| Vec3::from_array([(); 3].map(|()| random(-far, far)));
        let middle = Part {
            is_box: false,
            at: Vec3::ZERO,
            size: Vec3::splat(0.3),
        };
        // Each overlaps the ball in the middle, so together they are one piece.
        let mut kept = vec![middle];
        for part in 0..5 {
            let at = place(0.29) + place(0.29);
            let size = place(0.25).abs() + 0.04;
            let reach = at.abs() - 0.1;
            kept.push(Part {
                is_box: part % 2 == 0,
                at,
                size: if part % 2 == 0 {
                    size.max(reach)
                } else {
                    Vec3::splat(at.length().max(0.3) - 0.2)
                },
            });
        }
        let to = |parts: &[Part], p: Vec3| {
            let all = parts.iter().map(|part| part.distance(p));
            all.fold(f32::MAX, f32::min)
        };
        let mut crumbs: Vec<Part> = Vec::new();
        for _ in 0..4000 {
            let at = place(0.9);
            let size = Vec3::splat(voxel * (1.0 + 2.0 * place(1.0).x.abs()));
            let gap = (to(&kept, at) - size.x) / voxel;
            if (1.5..5.0).contains(&gap) && to(&crumbs, at) > size.x + 2.0 * voxel {
                crumbs.push(Part {
                    is_box: false,
                    at,
                    size,
                });
            }
        }
        assert!(crumbs.len() > 20, "{}", crumbs.len());
        let script = [&kept[..], &crumbs]
            .concat()
            .iter()
            .fold("1e3".to_owned(), |all, part| {
                format!("min({all}, {})", part.script())
            });
        let [_, after] = before_and_after(&grid, &format!("return {script};"), band);
        let after = Field::sparse(&after);
        let mut offs = Vec::new();
        for v in voxels(&grid) {
            let p = grid.voxel_center(v);
            let (alone, crumb) = (to(&kept, p), to(&crumbs, p));
            if alone > 0.0 && alone < 10.0 * voxel && crumb < alone {
                offs.push((after.at(v) - alone) / voxel);
            }
        }
        offs.sort_by(f32::total_cmp);
        let at = |part: f32| offs[((offs.len() - 1) as f32 * part) as usize];
        // A distance that is too small would leave a bump after a later offset, so that is not
        // allowed. One that is too large does less harm. This happens at sharp edges, which the
        // grid rounds off by almost a voxel, and it is rarely more than that.
        let told = [at(0.0), at(0.5), at(0.999), at(1.0)];
        assert!(told[0] > -0.1, "shape {shape}: {told:?}");
        assert!(
            told[1] < 0.05 && told[2] < 1.0 && told[3] < 3.0,
            "shape {shape}: {told:?}"
        );
    }
}
