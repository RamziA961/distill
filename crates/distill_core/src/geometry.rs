//! Axis-aligned boxes and triangles.

use glam::Vec3;

/// An axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    /// A box that contains nothing. Growing it by a point gives a box around that point.
    pub const EMPTY: Self = Self {
        min: Vec3::INFINITY,
        max: Vec3::NEG_INFINITY,
    };

    /// The box from the corner `min` to the corner `max`.
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    /// Whether the box contains no points, as [`Aabb::EMPTY`] does not.
    pub fn is_empty(&self) -> bool {
        self.min.cmpgt(self.max).any()
    }

    /// The smallest box containing `self` and `point`.
    pub fn grow(self, point: Vec3) -> Self {
        Self {
            min: self.min.min(point),
            max: self.max.max(point),
        }
    }

    /// The smallest box containing both boxes.
    pub fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// The lengths of the sides.
    pub fn extent(&self) -> Vec3 {
        self.max - self.min
    }

    /// The point in the middle.
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Whether `other` lies entirely inside `self`. Shared faces count as inside.
    pub fn contains(&self, other: &Self) -> bool {
        self.min.cmple(other.min).all() && self.max.cmpge(other.max).all()
    }

    /// Whether the boxes have a point in common. Boxes that only touch have one too.
    pub fn overlaps(&self, other: &Self) -> bool {
        self.min.cmple(other.max).all() && self.max.cmpge(other.min).all()
    }

    /// The Euclidean distance from `point` to the box, which is zero for points inside it.
    pub fn distance_to(&self, point: Vec3) -> f32 {
        (self.min - point)
            .max(point - self.max)
            .max(Vec3::ZERO)
            .length()
    }

    /// Where the ray from `origin` along `direction` enters the box and where it leaves it, as multiples
    /// of `direction`. If it starts inside, it enters at 0.
    pub fn crossed_by(&self, origin: Vec3, direction: Vec3) -> Option<[f32; 2]> {
        // Between each two opposite sides, the ray is in a slab. In the box, it is in all three.
        let [one, other] = [self.min, self.max].map(|corner| (corner - origin) / direction);
        // If the ray runs along a side, this is 0 / 0. It is then always in that slab.
        let is_along = one.is_nan_mask() | other.is_nan_mask();
        let enters = Vec3::select(is_along, Vec3::NEG_INFINITY, one.min(other));
        let leaves = Vec3::select(is_along, Vec3::INFINITY, one.max(other));
        let (enters, leaves) = (enters.max_element().max(0.0), leaves.min_element());
        // If the ray runs beside a slab and never gets into it, this is infinite.
        (enters <= leaves && enters.is_finite()).then_some([enters, leaves])
    }
}

/// How far places near `corners` can be off because a float only has so many digits. Further from the
/// origin, this is more.
pub(crate) fn rounding(corners: impl IntoIterator<Item = Vec3>) -> f32 {
    let furthest = corners.into_iter().map(|corner| corner.abs().max_element());
    2.0 * f32::EPSILON * furthest.fold(0.0, f32::max)
}

/// A triangle given by its three corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    pub a: Vec3,
    pub b: Vec3,
    pub c: Vec3,
}

impl Triangle {
    /// The triangle with these corners.
    pub fn new(a: Vec3, b: Vec3, c: Vec3) -> Self {
        Self { a, b, c }
    }

    /// The point in the middle, which is the average of the corners.
    pub fn centroid(&self) -> Vec3 {
        (self.a + self.b + self.c) / 3.0
    }

    /// The box around the triangle.
    pub fn bounds(&self) -> Aabb {
        Aabb::new(
            self.a.min(self.b).min(self.c),
            self.a.max(self.b).max(self.c),
        )
    }

    /// Whether all coordinates are finite numbers.
    pub fn is_finite(&self) -> bool {
        self.a.is_finite() && self.b.is_finite() && self.c.is_finite()
    }

    /// Where the ray from `origin` along `direction` meets the triangle, as a multiple of `direction`.
    /// It counts from both sides.
    ///
    /// This is the method of Möller and Trumbore.
    pub fn hit(&self, origin: Vec3, direction: Vec3) -> Option<f32> {
        /// How far past an edge still counts, as a part of the triangle. A ray could otherwise slip
        /// through between two triangles because of rounding, which is more for a small triangle that
        /// is far away.
        const PAST: f32 = 1e-3;
        let (ab, ac) = (self.b - self.a, self.c - self.a);
        let across = direction.cross(ac);
        let scale = 1.0 / ab.dot(across);
        let from_a = origin - self.a;
        let along_ab = from_a.dot(across) * scale;
        let side = from_a.cross(ab);
        let along_ac = direction.dot(side) * scale;
        let at = ac.dot(side) * scale;
        // For a ray along the triangle's plane, `scale` is not finite, and these are never all true.
        let is_inside = along_ab >= -PAST && along_ac >= -PAST && along_ab + along_ac <= 1.0 + PAST;
        (is_inside && at >= 0.0 && at.is_finite()).then_some(at)
    }

    /// The point on the triangle closest to `p`.
    ///
    /// The method is from Ericson, *Real-Time Collision Detection*, 5.1.5. It mirrors
    /// `closest_point_on_triangle` in distill_script's `distance_fns.wesl`.
    pub fn closest_point(&self, p: Vec3) -> Vec3 {
        let (a, b, c) = (self.a, self.b, self.c);
        let ab = b - a;
        let ac = c - a;

        let ap = p - a;
        let d1 = ab.dot(ap);
        let d2 = ac.dot(ap);
        if d1 <= 0.0 && d2 <= 0.0 {
            return a;
        }

        let bp = p - b;
        let d3 = ab.dot(bp);
        let d4 = ac.dot(bp);
        if d3 >= 0.0 && d4 <= d3 {
            return b;
        }

        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            return a + ab * (d1 / (d1 - d3));
        }

        let cp = p - c;
        let d5 = ab.dot(cp);
        let d6 = ac.dot(cp);
        if d6 >= 0.0 && d5 <= d6 {
            return c;
        }

        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            return a + ac * (d2 / (d2 - d6));
        }

        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
        }

        let denom = 1.0 / (va + vb + vc);
        a + ab * (vb * denom) + ac * (vc * denom)
    }

    /// The distance from `p` to the closest point on the triangle.
    pub fn distance_to(&self, p: Vec3) -> f32 {
        (self.closest_point(p) - p).length()
    }

    /// The triangle's normal, scaled by its area. It points to the side from which the vertices
    /// run counter-clockwise.
    pub fn area_normal(&self) -> Vec3 {
        0.5 * (self.b - self.a).cross(self.c - self.a)
    }

    /// The signed solid angle that the triangle subtends at `p`, in steradians. It is positive
    /// when `p` is behind the triangle, on the side opposite [`Self::area_normal`]. The angles
    /// of a closed mesh wound outward therefore sum to 4π inside it and to 0 outside.
    ///
    /// The method is from Van Oosterom and Strackee, *The solid angle of a plane triangle*
    /// (1983). It mirrors `solid_angle` in distill_gpu's `voxelize.wesl`.
    pub fn solid_angle(&self, p: Vec3) -> f32 {
        let (a, b, c) = (self.a - p, self.b - p, self.c - p);
        let (la, lb, lc) = (a.length(), b.length(), c.length());
        let det = a.dot(b.cross(c));
        let den = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
        2.0 * det.atan2(den)
    }
}

/// The volume that closed triangles enclose. It is positive when they face outward.
pub fn volume_inside(triangles: impl IntoIterator<Item = Triangle>) -> f64 {
    let mut triangles = triangles.into_iter().peekable();
    // Far from the origin, rounding would hide the volume of something small. So it is measured from
    // a point that is close, and not in an `f32`.
    let from = (triangles.peek()).map_or(Vec3::ZERO, |triangle| triangle.a);
    triangles
        .map(|triangle| {
            let [a, b, c] = [triangle.a, triangle.b, triangle.c]
                .map(|corner| corner.as_dvec3() - from.as_dvec3());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_triangle() -> Triangle {
        Triangle::new(Vec3::ZERO, Vec3::X, Vec3::Y)
    }

    #[test]
    fn a_ray_crosses_only_the_boxes_in_its_way() {
        let bounds = Aabb::new(Vec3::ONE, Vec3::splat(3.0));
        let cross = |origin, direction| bounds.crossed_by(origin, direction);
        assert_eq!(cross(Vec3::ZERO, Vec3::ONE), Some([1.0, 3.0]));
        assert_eq!(cross(Vec3::splat(2.0), Vec3::X), Some([0.0, 1.0]));
        assert_eq!(cross(Vec3::ZERO, Vec3::NEG_ONE), None, "behind");
        for beside in [0.0, 4.0] {
            assert_eq!(cross(Vec3::new(0.0, 2.0, beside), Vec3::X), None);
        }
        let along_side = Vec3::new(0.0, 2.0, 1.0);
        assert_eq!(cross(along_side, Vec3::X), Some([1.0, 3.0]));
    }

    #[test]
    fn closest_point_in_each_region() {
        let t = unit_triangle();
        // Above the face, the closest point is straight below.
        assert_eq!(
            t.closest_point(Vec3::new(0.25, 0.25, 2.0)),
            Vec3::new(0.25, 0.25, 0.0)
        );
        // Beyond each vertex.
        assert_eq!(t.closest_point(Vec3::new(-1.0, -1.0, 0.0)), t.a);
        assert_eq!(t.closest_point(Vec3::new(2.0, -0.5, 0.0)), t.b);
        assert_eq!(t.closest_point(Vec3::new(-0.5, 2.0, 0.0)), t.c);
        // Beyond each edge.
        assert_eq!(
            t.closest_point(Vec3::new(0.5, -1.0, 0.0)),
            Vec3::new(0.5, 0.0, 0.0)
        );
        assert_eq!(
            t.closest_point(Vec3::new(-1.0, 0.5, 0.0)),
            Vec3::new(0.0, 0.5, 0.0)
        );
        assert!(
            t.closest_point(Vec3::new(1.0, 1.0, 0.0))
                .abs_diff_eq(Vec3::new(0.5, 0.5, 0.0), 1e-6)
        );
    }

    #[test]
    fn aabb_distance_is_zero_inside_and_euclidean_outside() {
        let b = Aabb::new(Vec3::ZERO, Vec3::ONE);
        assert_eq!(b.distance_to(Vec3::splat(0.5)), 0.0);
        assert_eq!(b.distance_to(Vec3::new(3.0, 0.5, 0.5)), 2.0);
        assert!((b.distance_to(Vec3::new(2.0, 2.0, 0.5)) - 2f32.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn solid_angle_of_a_face_seen_from_a_cube_center_is_a_sixth_of_the_sphere() {
        // One face of the cube [-1, 1]^3, wound so its normal points out (+z).
        let face = [
            Triangle::new(
                Vec3::new(-1.0, -1.0, 1.0),
                Vec3::new(1.0, -1.0, 1.0),
                Vec3::new(1.0, 1.0, 1.0),
            ),
            Triangle::new(
                Vec3::new(-1.0, -1.0, 1.0),
                Vec3::new(1.0, 1.0, 1.0),
                Vec3::new(-1.0, 1.0, 1.0),
            ),
        ];
        let inside: f32 = face.iter().map(|t| t.solid_angle(Vec3::ZERO)).sum();
        assert!((inside - 4.0 * std::f32::consts::PI / 6.0).abs() < 1e-5);
        // Seen from in front, the same face subtends a negative angle.
        let front: f32 = face
            .iter()
            .map(|t| t.solid_angle(Vec3::new(0.0, 0.0, 3.0)))
            .sum();
        assert!(front < 0.0);
        assert!(face[0].area_normal().z > 0.0);
    }

    #[test]
    fn empty_aabb_grows_to_a_point() {
        assert!(Aabb::EMPTY.is_empty());
        let b = Aabb::EMPTY.grow(Vec3::ONE);
        assert!(!b.is_empty());
        assert_eq!(b, Aabb::new(Vec3::ONE, Vec3::ONE));
    }

    #[test]
    fn the_volume_does_not_depend_on_where_a_mesh_is() {
        let far = Vec3::new(5000.0, -3500.0, 6500.0);
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z].map(|corner| far + corner);
        let sides = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let triangles = sides.map(|[a, b, c]| Triangle::new(corners[a], corners[b], corners[c]));
        assert!((volume_inside(triangles) - 1.0 / 6.0).abs() < 1e-9);
    }
}
