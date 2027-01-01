//! Writes a solid as a STEP file, which other programs for engineering can open.
//!
//! STEP is a standard, ISO 10303. A file is a list of numbered entries that refer to each other: a
//! face names its surface and its borders, a border names its edges, and an edge names its curve and
//! its corners. The entries are those of part 214 of the standard. Lengths are in millimetres.

use std::fmt::{Display, Write};

use glam::DVec3;

use crate::{
    check::Checked,
    solid::{Body, Curve, Solid},
    spline::Spline,
    surface::Surface,
};

/// The text of a STEP file with the given solid. One unit of the model is one millimetre. `name` is
/// what other programs call the part.
pub fn write_step(checked: &Checked, name: &str) -> String {
    let mut entries = Entries::default();
    let name = text(name);
    let breps = entries.bodies(checked.solid(), &name);
    entries.product(&breps, &name, checked.solid().exact());
    format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(({name}),'2;1');\n\
         FILE_NAME({name},'',(''),(''),'distill','distill','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\n\
         ENDSEC;\n\
         DATA;\n\
         {}\
         ENDSEC;\n\
         END-ISO-10303-21;\n",
        entries.text
    )
}

/// The number of an entry. Others refer to it by this.
#[derive(Clone, Copy)]
struct Id(usize);

impl Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The entries that are written so far.
#[derive(Default)]
struct Entries {
    text: String,
    count: usize,
}

impl Entries {
    fn add(&mut self, entry: impl Display) -> Id {
        self.count += 1;
        let id = Id(self.count);
        writeln!(self.text, "{id}={entry};").expect("text can always grow");
        id
    }

    fn point(&mut self, point: DVec3) -> Id {
        self.add(format!("CARTESIAN_POINT('',{})", vector(point)))
    }

    fn direction(&mut self, direction: DVec3) -> Id {
        self.add(format!("DIRECTION('',{})", vector(direction)))
    }

    /// A place with a main direction, and one that angles around it are measured from.
    fn placement(&mut self, point: DVec3, main: DVec3, from: DVec3) -> Id {
        let (point, main, from) = (
            self.point(point),
            self.direction(main),
            self.direction(from),
        );
        self.add(format!("AXIS2_PLACEMENT_3D('',{point},{main},{from})"))
    }

    /// The same, where it does not matter what angles are measured from.
    fn around(&mut self, point: DVec3, main: DVec3) -> Id {
        self.placement(point, main, main.any_orthonormal_vector())
    }

    fn bodies(&mut self, solid: &Solid, name: &str) -> Vec<Id> {
        let corners: Vec<Id> = (solid.corners.iter())
            .map(|corner| {
                let point = self.point(*corner);
                self.add(format!("VERTEX_POINT('',{point})"))
            })
            .collect();
        let edges: Vec<Id> = (solid.edges.iter())
            .map(|edge| {
                let curve = self.curve(&edge.curve, edge.corners[0] == edge.corners[1]);
                let [start, end] = edge.corners.map(|corner| corners[corner]);
                self.add(format!("EDGE_CURVE('',{start},{end},{curve},.T.)"))
            })
            .collect();
        let faces: Vec<Id> = (0..solid.faces.len())
            .map(|face| self.face(solid, face, &edges))
            .collect();
        (solid.bodies.iter())
            .map(|body| self.body(body, &faces, name))
            .collect()
    }

    fn body(&mut self, body: &Body, faces: &[Id], name: &str) -> Id {
        let mut shell = |of: &[usize]| {
            let faces = list(of.iter().map(|face| faces[*face]));
            self.add(format!("CLOSED_SHELL('',{faces})"))
        };
        let outside = shell(&body.outside);
        let voids: Vec<Id> = body.voids.iter().map(|void| shell(void)).collect();
        if voids.is_empty() {
            return self.add(format!("MANIFOLD_SOLID_BREP({name},{outside})"));
        }
        // The faces around a void already point into it, which is out of the body.
        let voids: Vec<Id> = (voids.into_iter())
            .map(|void| self.add(format!("ORIENTED_CLOSED_SHELL('',*,{void},.T.)")))
            .collect();
        self.add(format!("BREP_WITH_VOIDS({name},{outside},{})", list(voids)))
    }

    fn curve(&mut self, curve: &Curve, is_closed: bool) -> Id {
        match curve {
            Curve::Line { from, to } => {
                let start = self.point(*from);
                let direction = self.direction((*to - *from).normalize());
                let along = self.add(format!("VECTOR('',{direction},1.)"));
                self.add(format!("LINE('',{start},{along})"))
            }
            Curve::Circle(circle) => {
                let place = self.placement(circle.center, circle.axis, circle.out);
                self.add(format!("CIRCLE('',{place},{})", number(circle.radius)))
            }
            Curve::Spline(spline) => self.spline(spline, is_closed),
        }
    }

    fn spline(&mut self, spline: &Spline, is_closed: bool) -> Id {
        let controls: Vec<Id> = spline.controls.iter().map(|at| self.point(*at)).collect();
        let last = spline.knots.len() - 1;
        let times = (0..=last).map(|i| {
            if i == 0 || i == last {
                Spline::TIMES_AT_ENDS
            } else {
                1
            }
        });
        self.add(format!(
            "B_SPLINE_CURVE_WITH_KNOTS('',{},{},.UNSPECIFIED.,{},.F.,{},{},.UNSPECIFIED.)",
            Spline::DEGREE,
            list(controls),
            truth(is_closed),
            list(times),
            list(spline.knots.iter().map(|knot| number(*knot))),
        ))
    }

    fn surface(&mut self, surface: &Surface) -> Id {
        match surface {
            Surface::Plane(plane) => {
                let place = self.around(plane.normal * plane.offset, plane.normal);
                self.add(format!("PLANE('',{place})"))
            }
            Surface::Sphere(sphere) => {
                let place = self.around(sphere.center, DVec3::Z);
                let radius = number(sphere.radius);
                self.add(format!("SPHERICAL_SURFACE('',{place},{radius})"))
            }
            Surface::Cylinder(cylinder) => {
                let place = self.around(cylinder.axis.point, cylinder.axis.direction);
                let radius = number(cylinder.radius);
                self.add(format!("CYLINDRICAL_SURFACE('',{place},{radius})"))
            }
            Surface::Cone(cone) => {
                let place = self.around(cone.axis.point, cone.axis.direction);
                let (radius, angle) = (number(cone.radius), number(cone.angle));
                self.add(format!("CONICAL_SURFACE('',{place},{radius},{angle})"))
            }
            Surface::Torus(torus) => {
                let place = self.around(torus.axis.point, torus.axis.direction);
                let (ring, tube) = (number(torus.ring), number(torus.tube));
                self.add(format!("TOROIDAL_SURFACE('',{place},{ring},{tube})"))
            }
        }
    }

    fn face(&mut self, solid: &Solid, index: usize, edges: &[Id]) -> Id {
        let face = &solid.faces[index];
        let surface = self.surface(&face.surface);
        let outer = solid.outer_border(index);
        let mut borders: Vec<Id> = (face.borders.iter().enumerate())
            .map(|(i, border)| {
                let stretches: Vec<Id> = (border.iter())
                    .map(|stretch| {
                        let (edge, forwards) = (edges[stretch.edge], truth(stretch.forwards));
                        self.add(format!("ORIENTED_EDGE('',*,*,{edge},{forwards})"))
                    })
                    .collect();
                let ring = self.add(format!("EDGE_LOOP('',{})", list(stretches)));
                let kind = if outer == Some(i) {
                    "FACE_OUTER_BOUND"
                } else {
                    "FACE_BOUND"
                };
                self.add(format!("{kind}('',{ring},.T.)"))
            })
            .collect();
        if let Some(tip) = solid.tip(index) {
            // The tip of a cone is a border that is only a point.
            let point = self.point(tip);
            let vertex = self.add(format!("VERTEX_POINT('',{point})"));
            let ring = self.add(format!("VERTEX_LOOP('',{vertex})"));
            borders.push(self.add(format!("FACE_BOUND('',{ring},.T.)")));
        }
        let (borders, faces_out) = (list(borders), truth(face.faces_out));
        self.add(format!("ADVANCED_FACE('',{borders},{surface},{faces_out})"))
    }

    /// What the standard wants to know besides the shape: the units, how `exact` it is, and which
    /// product it is.
    fn product(&mut self, breps: &[Id], name: &str, exact: f64) {
        let length = self.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        let angle = self.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
        let solid_angle = self.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
        let exact = self.add(format!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),{length},\
             'distance_accuracy_value','')",
            number(exact)
        ));
        let context = self.add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)\
             GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({exact}))\
             GLOBAL_UNIT_ASSIGNED_CONTEXT(({length},{angle},{solid_angle}))\
             REPRESENTATION_CONTEXT('',''))"
        ));
        let origin = self.placement(DVec3::ZERO, DVec3::Z, DVec3::X);
        let items = list([origin].iter().chain(breps));
        let shape = self.add(format!(
            "ADVANCED_BREP_SHAPE_REPRESENTATION({name},{items},{context})"
        ));
        let application = self.add("APPLICATION_CONTEXT('automotive design')");
        self.add(format!(
            "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,\
             {application})"
        ));
        let context = self.add(format!("PRODUCT_CONTEXT('',{application},'mechanical')"));
        let product = self.add(format!("PRODUCT({name},{name},'',({context}))"));
        self.add(format!(
            "PRODUCT_RELATED_PRODUCT_CATEGORY('part','',({product}))"
        ));
        let formation = self.add(format!("PRODUCT_DEFINITION_FORMATION('','',{product})"));
        let context = self.add(format!(
            "PRODUCT_DEFINITION_CONTEXT('part definition',{application},'design')"
        ));
        let definition = self.add(format!(
            "PRODUCT_DEFINITION('design','',{formation},{context})"
        ));
        let whole = self.add(format!("PRODUCT_DEFINITION_SHAPE('','',{definition})"));
        self.add(format!("SHAPE_DEFINITION_REPRESENTATION({whole},{shape})"));
    }
}

/// A number in the way of the standard, which always has a point in it.
fn number(value: f64) -> String {
    // Adding zero turns -0 into 0.
    let written = format!("{:E}", value + 0.0);
    let (digits, power) = written.split_once('E').expect("it was written with an E");
    let point = if digits.contains('.') { "" } else { "." };
    match power {
        "0" => format!("{digits}{point}"),
        _ => format!("{digits}{point}E{power}"),
    }
}

fn vector(vector: DVec3) -> String {
    list(vector.to_array().map(number))
}

fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| item.to_string()).collect();
    format!("({})", items.join(","))
}

fn truth(value: bool) -> &'static str {
    if value { ".T." } else { ".F." }
}

/// A name in quotes. Files are plain ASCII, so other characters are written as numbers.
fn text(name: &str) -> String {
    let mut out = String::from("'");
    for letter in name.chars() {
        match letter {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(letter),
            _ => {
                write!(out, "\\X4\\{:08X}\\X0\\", u32::from(letter)).expect("text can always grow")
            }
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests;
