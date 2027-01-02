//! Tests of the mode that shows the mesh that an export would write, and what is wrong with it.

use super::*;
use crate::view::{
    camera::orbit::OrbitCamera,
    exported_view::{ExportedTools, ExportedView, Kind, Progress},
    mode::Mode,
};

/// The row of the edges around holes in the list of problems.
const OPEN: &str = "Open edges";

/// The app in the mode for the exported mesh, which has holes.
fn unsound() -> TestApp {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_cut_off(&mut app);
    app.enter(Icon::ExportedMesh);
    app.run_until(|app| count(app, Kind::Hole).is_some());
    app.settle();
    app
}

fn view(app: &TestApp) -> &ExportedView {
    app.app.world().resource()
}

/// Whether the edges around holes are marked.
fn is_marked(app: &TestApp) -> bool {
    let tools = app.app.world().resource::<ExportedTools>();
    (tools.problems.as_ref()).is_some_and(|marking| marking.has(Kind::Hole))
}

/// How many problems of this `kind` the mesh has, or `None` if there is no mesh yet.
fn count(app: &TestApp, kind: Kind) -> Option<usize> {
    match view(app).progress() {
        Progress::Done(found) => found
            .problems()
            .find_map(|(of, count)| (of == kind).then_some(count)),
        Progress::Failed(_) | Progress::Making => None,
    }
}

fn target(app: &mut TestApp) -> Vec3 {
    let mut cameras = app.app.world_mut().query::<&OrbitCamera>();
    cameras.single(app.app.world()).unwrap().target
}

/// This is said in the same corner as all other work.
#[tag(export)]
#[test]
fn the_view_says_at_the_right_that_the_mesh_is_being_made() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_cut_off(&mut app);
    app.settle();
    let making = "Making the mesh…";
    assert!(!app.shows(making));
    app.enter(Icon::ExportedMesh);
    app.run_until(|app| app.shows(making));
    let place = |label| {
        let node = app.drawn().get_by_label(label).0;
        node.bounding_box().unwrap()
    };
    // The toolbar is in the middle, and this is its last button.
    assert!(place(making).x0 > place(Icon::Help.glyph()).x1);
    app.run_until(|app| count(app, Kind::Hole).is_some());
    app.run_until(|app| !app.shows(making));
}

/// Each mode only has its own tools, and nothing is marked in a mesh at first.
#[tag(export)]
#[test]
fn the_toolbar_has_the_tools_of_the_mode() {
    let mut app = unsound();
    let [section, wireframe] = [Icon::Section, Icon::Wireframe].map(Icon::glyph);
    assert!(app.shows(wireframe) && !app.shows(section));
    assert!(!app.shows(OPEN));

    app.click(Icon::Problems.glyph());
    assert!(app.shows(OPEN));
    assert!(!is_marked(&app));
    app.click(OPEN);
    assert!(is_marked(&app));

    app.enter(Icon::Field);
    assert!(app.shows(section) && !app.shows(wireframe));
    app.enter(Icon::ExportedMesh);
    assert!(!is_marked(&app));
}

#[tag(export)]
#[test]
fn the_camera_goes_from_one_problem_of_the_mesh_to_the_next() {
    let mut app = unsound();
    let count = count(&app, Kind::Hole).unwrap();
    assert!(count > 1, "{count}");
    app.click(Icon::Problems.glyph());
    app.click(OPEN);
    let start = target(&mut app);
    app.click(Icon::Next.glyph());
    let first = target(&mut app);
    assert_ne!(first, start);
    app.click(Icon::Next.glyph());
    assert!(app.shows(&format!("2 of {count}")));
    assert_ne!(target(&mut app), first);
    app.click(Icon::Previous.glyph());
    assert_eq!(target(&mut app), first);
    // Before the first comes the last.
    app.click(Icon::Previous.glyph());
    assert!(app.shows(&format!("{count} of {count}")));
}

/// The mesh is always that of the result as it is now.
#[tag(export)]
#[test]
fn the_mesh_is_made_again_when_the_steps_change() {
    let mut app = unsound();
    command::run(app.app.world_mut(), Command::Undo).unwrap();
    // There is nothing to export now, which the corner of the view says.
    app.run_until(|app| matches!(view(app).progress(), Progress::Failed(_)));
    add_step(&mut app);
    app.run_until(|app| count(app, Kind::Hole) == Some(0));
    let Progress::Done(found) = view(&app).progress() else {
        panic!("the mesh was there");
    };
    let of_mesh = found.totals.volume;
    let of_field = volume(&mut app);
    assert!(
        (of_mesh / of_field - 1.0).abs() < 0.02,
        "{of_mesh} {of_field}"
    );
    assert_eq!(*app.app.world().resource::<Mode>(), Mode::Mesh);
}

/// The preview is kept with the result, but an export does not read it.
#[tag(export)]
#[test]
fn the_mesh_is_kept_when_only_the_preview_changes() {
    let mut app = unsound();
    let world = app.app.world_mut();
    let mut results = world.query::<&mut distill_bevy::SdfData>();
    results.single_mut(world).unwrap().set_changed();
    app.frame();
    assert!(count(&app, Kind::Hole).is_some());
}

/// The user may have turned the camera away in the meantime.
#[tag(export)]
#[test]
fn the_camera_goes_back_to_the_only_problem() {
    let mut app = unsound();
    app.click(Icon::Problems.glyph());
    let look = |app: &mut TestApp| {
        let mut tools = app.app.world_mut().resource_mut::<ExportedTools>();
        let marking = tools.problems.as_mut().unwrap();
        marking.look_at_next(Kind::Hole, 1, true);
        app.frame();
        target(app)
    };
    let first = look(&mut app);
    let world = app.app.world_mut();
    let mut cameras = world.query::<&mut OrbitCamera>();
    cameras.single_mut(world).unwrap().target += Vec3::X;
    assert_eq!(look(&mut app), first);
}

/// A field that is solid everywhere has no surface, so an export would fail as well.
#[tag(export)]
#[test]
fn a_result_without_a_surface_has_no_mesh() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    let step = Command::AddStep {
        name: None,
        script: Some("fn sdf(p: vec3<f32>, d: f32) -> f32 { return -1.0; }".to_string()),
        built_in: None,
        ready_made: None,
    };
    command::run(app.app.world_mut(), step).unwrap();
    app.enter(Icon::ExportedMesh);
    app.run_until(|app| !matches!(view(app).progress(), Progress::Making));
    assert!(matches!(view(&app).progress(), Progress::Failed(_)));
}
