//! Tests of the mode that shows whether the model can become a solid, and what is in the way.

use distill_solid::Kind::{self, FreeShape, SoftSeam, TooSmall};

use super::*;
use crate::view::{
    camera::orbit::OrbitCamera,
    exported_view::{self, ExportedView, MadeOf, MeshTools, Progress},
    mode::Mode,
};

/// What the list says if nothing is in the way.
const SOLID: &str = "A solid with true faces";

/// A box, which has six flat faces.
const BOX: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let q = abs(p) - vec3(0.5, 0.4, 0.3);
    return length(max(q, vec3(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}";

/// A ball that is wider than high, which is neither flat nor round.
const EGG: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return 0.6 * (length(p * vec3(1.0, 1.6, 1.0)) - 0.6);
}";

/// A new object with a step that has this `script`, in the mode for the solid.
fn solid_of(script: &str) -> TestApp {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_script(&mut app, script);
    app.enter(Icon::Solid);
    app
}

/// How many faces there are, and what is in the way, if the work is done.
fn found(app: &TestApp) -> Option<(MadeOf, Vec<(Kind, usize)>)> {
    let view = app.app.world().resource::<ExportedView>();
    let Progress::Done(found) = view.progress() else {
        return None;
    };
    let problems = found.problems().map(|(kind, count)| match kind {
        exported_view::Kind::InSolid(kind) => (kind, count),
        kind => panic!("{kind:?} is a problem of a mesh"),
    });
    Some((found.made_of, problems.collect()))
}

/// Waits for the solid, and returns what was found.
fn wait(app: &mut TestApp) -> (MadeOf, Vec<(Kind, usize)>) {
    app.run_until(|app| found(app).is_some());
    app.settle();
    found(app).unwrap()
}

fn target(app: &mut TestApp) -> Vec3 {
    let mut cameras = app.app.world_mut().query::<&OrbitCamera>();
    cameras.single(app.app.world()).unwrap().target
}

#[tag(export)]
#[test]
fn a_box_is_a_solid_with_six_faces() {
    let mut app = solid_of(BOX);
    app.run_until(|app| app.shows("Looking for faces…"));
    assert_eq!(wait(&mut app), (MadeOf::Faces(6), vec![]));
    assert!(app.shows("6 faces") && app.shows(SOLID));
}

#[tag(export)]
#[test]
fn what_is_in_the_way_is_marked_at_once_and_gone_once_it_is_solved() {
    let mut app = solid_of(EGG);
    assert_eq!(wait(&mut app).1, [(FreeShape, 1)]);
    assert!(app.shows(FreeShape.name()) && app.shows(FreeShape.help()));
    let tools = app.app.world().resource::<MeshTools>();
    let marking = tools.problems.as_ref().unwrap();
    assert!(marking.has(exported_view::Kind::InSolid(FreeShape)));

    add_script(&mut app, BOX);
    app.run_until(|app| found(app).is_none());
    assert_eq!(wait(&mut app), (MadeOf::Faces(6), vec![]));
}

/// The work on the egg is under way when the box takes its place.
#[tag(export)]
#[test]
fn a_change_during_the_work_never_shows_the_old_solid() {
    let mut app = solid_of(EGG);
    app.run_until(|app| app.shows("Looking for faces…"));
    add_script(&mut app, BOX);
    assert_eq!(wait(&mut app).1, []);
}

/// A real part, with a seam that melts into its neighbours and small bits at the ends of it.
#[tag(export)]
#[test]
fn every_place_in_the_way_of_the_shaft_support_can_be_reached() {
    let part = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/examples/shaft_support.distill");
    let first = Some(First::File(part));
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    app.run_until(|app| app.shows(Icon::Solid.glyph()));
    app.enter(Icon::Solid);
    assert_eq!(wait(&mut app).1, [(SoftSeam, 1), (TooSmall, 4)]);

    // Only the row of the small ones is marked, so that there is one pair of arrows.
    app.click(SoftSeam.name());
    let mut places = vec![target(&mut app)];
    for number in 1..=4 {
        app.click(Icon::Next.glyph());
        assert!(app.shows(&format!("{number} of 4")));
        places.push(target(&mut app));
    }
    for (i, place) in places.iter().enumerate() {
        assert!(!places[..i].contains(place), "{places:?}");
    }
}

/// The tools of one mode mean nothing in the other.
#[tag(export)]
#[test]
fn the_mesh_and_the_solid_do_not_mix() {
    let mut app = solid_of(BOX);
    wait(&mut app);
    app.enter(Icon::ExportedMesh);
    assert!(!app.shows(SOLID));
    let progress = |app: &TestApp| match app.app.world().resource::<ExportedView>().progress() {
        Progress::Done(found) => Some(found.made_of),
        _ => None,
    };
    app.run_until(|app| progress(app).is_some());
    assert!(matches!(progress(&app), Some(MadeOf::Triangles(_))));
    assert!(app.app.world().resource::<MeshTools>().problems.is_none());

    app.enter(Icon::Solid);
    wait(&mut app);
    assert!(app.shows(SOLID));
    assert_eq!(*app.app.world().resource::<Mode>(), Mode::Solid);
}

/// The corner of the view says why there can be no solid.
#[tag(export)]
#[test]
fn a_model_that_cannot_have_a_solid_says_why() {
    let why = |app: &mut TestApp| {
        let mut why = None;
        app.run_until(|app| {
            let view = app.app.world().resource::<ExportedView>();
            matches!(view.progress(), Progress::Failed(_))
        });
        if let Progress::Failed(error) = app.app.world().resource::<ExportedView>().progress() {
            why = Some(error.to_string());
        }
        why.unwrap()
    };
    let mut app = solid_of("fn sdf(p: vec3<f32>, d: f32) -> f32 { return -1.0; }");
    assert!(why(&mut app).contains("no surface"));

    let first = Some(First::File(cow()));
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    app.run_until(|app| app.shows(Icon::Solid.glyph()));
    app.enter(Icon::Solid);
    assert!(why(&mut app).contains("imported mesh"));
}
