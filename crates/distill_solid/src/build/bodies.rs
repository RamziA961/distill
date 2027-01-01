//! Sorts the faces of a solid into separate bodies.

use std::f64::consts::PI;

use distill_core::{Triangle, volume_inside};

use crate::{net::Net, problem::Problem, solid::Body};

/// A closed group of faces that are connected. It goes around a body, or around a void in one.
struct Shell {
    faces: Vec<usize>,
    triangles: Vec<Triangle>,
    /// The volume inside, which is negative for a void.
    volume: f64,
}

/// The bodies of a mesh. `of` is the face of each of its triangles.
pub(super) fn bodies(net: &Net, of: &[usize]) -> Result<Vec<Body>, Vec<Problem>> {
    let shells = net.groups(|_| Some(())).into_iter().map(|group| {
        let mut faces: Vec<usize> = group.iter().map(|t| of[*t as usize]).collect();
        faces.sort_unstable();
        faces.dedup();
        let triangles: Vec<Triangle> =
            (group.iter().map(|t| net.mesh.triangle(*t as usize))).collect();
        Shell {
            faces,
            volume: volume_inside(triangles.iter().copied()),
            triangles,
        }
    });
    let (voids, outsides): (Vec<Shell>, Vec<Shell>) = shells.partition(|shell| shell.volume < 0.0);
    let mut bodies: Vec<Body> = (outsides.iter())
        .map(|shell| Body {
            outside: shell.faces.clone(),
            voids: Vec::new(),
        })
        .collect();
    for void in voids {
        let inside = (0..outsides.len())
            .filter(|i| outsides[*i].contains(&void))
            // A body can be in the void of a larger one.
            .min_by(|a, b| outsides[*a].volume.total_cmp(&outsides[*b].volume));
        let Some(body) = inside else {
            return Err(vec![Problem::Open(void.triangles[0].a.as_dvec3())]);
        };
        bodies[body].voids.push(void.faces);
    }
    Ok(bodies)
}

impl Shell {
    /// Whether `other` is inside. The two never cross.
    fn contains(&self, other: &Self) -> bool {
        let point = other.triangles[0].a;
        let around: f64 = (self.triangles.iter())
            .map(|triangle| f64::from(triangle.solid_angle(point)))
            .sum();
        // Seen from inside, the shell is all around, which is 4 π.
        around.abs() > 2.0 * PI
    }
}
