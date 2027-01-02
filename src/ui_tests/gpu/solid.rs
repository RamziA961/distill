//! Tests of the mode that shows whether the model can become a solid, and what is in the way.

use bevy::{
    camera::visibility::RenderLayers,
    input::{ButtonState, mouse::MouseButtonInput},
};
use distill_bevy::{PreviewView, RaymarchMaterial, RaymarchRenderTarget, SectionView};
use distill_solid::Kind::{self, FreeShape, SoftSeam, TooSmall};

use super::{
    picture::{complete_render_plugin, picture},
    *,
};
use crate::view::{
    camera::MainCamera,
    exported_view::{self, ExportedTools, ExportedView, MadeOf, Progress, SolidFaces},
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

/// A field that is solid everywhere, and so has no surface.
const FULL: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return -1.0; }";

/// A new object with a step that has this `script`, in the mode for the solid.
fn solid_of(script: &str) -> TestApp {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, complete_render_plugin());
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

/// Waits until it is clear that there can be no solid, and returns why.
fn failure(app: &mut TestApp) -> String {
    let why = |app: &TestApp| match app.app.world().resource::<ExportedView>().progress() {
        Progress::Failed(error) => Some(error.to_string()),
        _ => None,
    };
    app.run_until(|app| why(app).is_some());
    why(app).unwrap()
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
    let tools = app.app.world().resource::<ExportedTools>();
    let marking = tools.problems.as_ref().unwrap();
    assert!(marking.has(exported_view::Kind::InSolid(FreeShape)));

    add_script(&mut app, BOX);
    app.run_until(|app| found(app).is_none());
    assert_eq!(wait(&mut app), (MadeOf::Faces(6), vec![]));
}

/// Someone who hides the rest to work on one thing does not get it back with each change.
#[tag(export)]
#[test]
fn what_the_user_hides_stays_hidden_until_the_mode_is_entered_again() {
    let mut app = solid_of(EGG);
    wait(&mut app);
    let is_marked = |app: &TestApp| {
        let tools = app.app.world().resource::<ExportedTools>();
        let marking = tools.problems.as_ref().unwrap();
        marking.has(exported_view::Kind::InSolid(FreeShape))
    };
    app.click(FreeShape.name());
    assert!(!is_marked(&app));
    add_script(&mut app, &EGG.replace("1.6", "1.5"));
    app.run_until(|app| found(app).is_none());
    assert_eq!(wait(&mut app).1, [(FreeShape, 1)]);
    assert!(!is_marked(&app));

    app.enter(Icon::Field);
    app.enter(Icon::Solid);
    assert!(found(&app).is_some(), "the solid is still there");
    assert!(is_marked(&app));
}

/// A step that does not compile leaves the last model in place, which is not what the steps make.
#[tag(export)]
#[test]
fn a_broken_step_gets_no_verdict() {
    let mut app = solid_of(BOX);
    wait(&mut app);
    let set = |app: &mut TestApp, script: String| {
        let change = Command::SetScript { step: 0, script };
        command::run(app.app.world_mut(), change).unwrap();
    };
    set(&mut app, BOX.replace("0.5", "0.5 +"));
    assert!(failure(&mut app).contains("has an error"));
    assert!(!app.shows(SOLID));
    set(&mut app, BOX.to_string());
    assert_eq!(wait(&mut app), (MadeOf::Faces(6), vec![]));
}

/// The next broken step takes the place of the first, and the model stays the same.
#[tag(export)]
#[test]
fn the_reason_names_a_step_that_is_still_there() {
    let mut app = solid_of(BOX);
    add_script(&mut app, BOX);
    for (step, name) in ["first", "second"].into_iter().enumerate() {
        let name = name.to_string();
        let script = BOX.replace("0.5", "0.5 +");
        for change in [
            Command::RenameStep { step, name },
            Command::SetScript { step, script },
        ] {
            command::run(app.app.world_mut(), change).unwrap();
        }
    }
    app.run_until(|app| failure(app).contains("Step 1 (first)"));
    command::run(app.app.world_mut(), Command::RemoveStep { step: 0 }).unwrap();
    app.run_until(|app| failure(app).contains("Step 1 (second)"));
}

/// The tools and legends for the walls are only there in the mode for the field. The preview of the
/// field stays as it was set, for the pictures of an agent.
#[tag(export)]
#[test]
fn the_plain_model_stands_in_until_the_work_is_done() {
    let mut app = solid_of(EGG);
    app.app.world_mut().insert_resource(PreviewView::ThinWalls);
    app.run_until(|app| app.shows("Looking for faces…"));
    app.frame();
    let drawn = |app: &mut TestApp| {
        let world = app.app.world_mut();
        let mut drawn = world.query::<(
            &MeshMaterial3d<RaymarchMaterial>,
            &ViewVisibility,
            Option<&RenderLayers>,
            Has<RaymarchRenderTarget>,
        )>();
        let materials = world.resource::<Assets<RaymarchMaterial>>();
        let window = RenderLayers::default();
        let views = drawn.iter(world).map(|(material, seen, layers, is_field)| {
            let in_window = seen.get() && layers.is_none_or(|on| on.intersects(&window));
            let view = materials.get(material).unwrap().extension.view;
            (is_field, in_window, view)
        });
        let mut views: Vec<_> = views.collect();
        views.sort_by_key(|(is_field, ..)| !is_field);
        views
    };
    let field = (true, false, PreviewView::ThinWalls);
    let stand_in = (false, true, PreviewView::Shaded);
    assert_eq!(drawn(&mut app), [field, stand_in]);
    // It also does so after going straight to another mode while the work goes on.
    // The mesh could be there soon, so each mode only gets one frame.
    for mode in [Mode::Mesh, Mode::Solid] {
        app.app.world_mut().insert_resource(mode);
        app.frame();
        assert_eq!(drawn(&mut app), [field, stand_in]);
    }
    wait(&mut app);
    assert_eq!(drawn(&mut app), [field]);

    // Nothing takes the place of a solid that cannot be made.
    add_script(&mut app, FULL);
    failure(&mut app);
    app.settle();
    assert_eq!(drawn(&mut app), [field]);
}

/// The new step writes into another field.
#[tag(export)]
#[test]
fn the_plain_model_follows_a_change_during_the_work() {
    let mut app = solid_of(EGG);
    app.app.world_mut().insert_resource(SectionView {
        enabled: true,
        ..default()
    });
    app.run_until(|app| {
        let mut previews = app.app.world_mut().query::<&RaymarchRenderTarget>();
        previews.iter(app.app.world()).next().is_some()
    });
    app.frame();
    // What the preview draws, and then what stands in for it.
    let drawn = |app: &mut TestApp| {
        let world = app.app.world_mut();
        let mut drawn = world.query::<(
            &Mesh3d,
            &MeshMaterial3d<RaymarchMaterial>,
            Has<RaymarchRenderTarget>,
        )>();
        let materials = world.resource::<Assets<RaymarchMaterial>>();
        let mut drawn: Vec<_> = (drawn.iter(world))
            .map(|(mesh, material, is_preview)| {
                let drawn = &materials.get(material).unwrap().extension;
                let same = (mesh.clone(), drawn.field.clone(), drawn.grid);
                (is_preview, same, drawn.section)
            })
            .collect();
        drawn.sort_by_key(|(is_preview, ..)| !is_preview);
        let [preview, stand_in] = drawn.try_into().unwrap();
        (preview, stand_in)
    };
    let (before, _) = drawn(&mut app);
    add_script(&mut app, &EGG.replace("1.6", "1.5"));
    app.run_until(|app| {
        let (preview, stand_in) = drawn(app);
        assert!(preview.1 == stand_in.1, "one is behind the other");
        assert!(preview.2 != stand_in.2, "the section cuts both");
        let (_, field, _) = preview.1;
        field != before.1.1
    });
}

/// The picture looks down on the box, so its middle column goes from the top across an edge to the front.
#[tag(export)]
#[test]
fn a_dark_line_follows_the_edges_in_this_mode_only() {
    let mut app = solid_of(BOX);
    wait(&mut app);
    let has_line = |app: &mut TestApp| {
        let picture = picture(app, None);
        let column: Vec<u8> = (0..picture.height())
            .map(|y| picture.get_pixel(picture.width() / 2, y)[1])
            .collect();
        let light = 100;
        assert!(column.iter().any(|green| *green > light), "no box");
        // The line is a pixel wide, and can lie between two.
        column.windows(5).any(|near| {
            let beside = near[0].min(near[4]);
            beside > light && near[2] < beside - 30
        })
    };
    assert!(has_line(&mut app));
    app.enter(Icon::Field);
    assert!(!has_line(&mut app));
}

/// Moves the pointer to where `point`, which is in the space of the model, is drawn.
fn point_at(app: &mut TestApp, point: Vec3) {
    let world = app.app.world_mut();
    let mut solids = world.query_filtered::<&GlobalTransform, With<SolidFaces>>();
    let point = solids.single(world).unwrap().transform_point(point);
    let mut cameras = world.query_filtered::<(&Camera, &GlobalTransform), With<MainCamera>>();
    let (camera, placement) = cameras.single(world).unwrap();
    let at = camera.world_to_viewport(placement, point).unwrap();
    let mut windows = world.query_filtered::<&mut Window, With<PrimaryWindow>>();
    windows
        .single_mut(world)
        .unwrap()
        .set_cursor_position(Some(at));
    app.frame();
}

/// Presses or releases the left button where the pointer is.
fn press(app: &mut TestApp, state: ButtonState) {
    let world = app.app.world_mut();
    let mut windows = world.query_filtered::<Entity, With<PrimaryWindow>>();
    let window = windows.single(world).unwrap();
    world.write_message(MouseButtonInput {
        button: MouseButton::Left,
        state,
        window,
    });
    app.frame();
}

/// How many parts the drawing of the solid has. Each face that stands out adds one.
fn parts(app: &mut TestApp) -> usize {
    let world = app.app.world_mut();
    let mut solids = world.query_filtered::<&Children, With<SolidFaces>>();
    solids.single(world).unwrap().len()
}

/// Clicks where the pointer is.
fn click(app: &mut TestApp) {
    press(app, ButtonState::Pressed);
    press(app, ButtonState::Released);
}

/// The front of the box is 1 wide and 0.8 high, and the top is 1 wide and 0.6 deep.
#[tag(export)]
#[test]
fn a_click_says_what_a_face_is() {
    const FRONT: Vec3 = Vec3::new(0.1, 0.1, 0.3);
    const TOP: Vec3 = Vec3::new(0.1, 0.4, 0.1);
    const BESIDE: Vec3 = Vec3::new(0.8, 0.1, 0.3);
    let mut app = solid_of(BOX);
    wait(&mut app);
    let says = |app: &mut TestApp, area: &str| {
        app.settle();
        app.shows(&format!("Flat face  ·  area {area}"))
    };
    point_at(&mut app, BESIDE);
    let plain = parts(&mut app);

    point_at(&mut app, FRONT);
    assert_eq!(parts(&mut app), plain + 1);
    assert!(!says(&mut app, "0.8000"), "only a click selects");
    click(&mut app);
    assert_eq!(parts(&mut app), plain + 1);
    assert!(says(&mut app, "0.8000"));

    // The camera turns with the drag, and the front stays selected.
    point_at(&mut app, TOP);
    assert_eq!(parts(&mut app), plain + 2);
    press(&mut app, ButtonState::Pressed);
    point_at(&mut app, BESIDE);
    press(&mut app, ButtonState::Released);
    assert!(says(&mut app, "0.8000"));

    point_at(&mut app, TOP);
    click(&mut app);
    assert!(says(&mut app, "0.6000"));
    point_at(&mut app, BESIDE);
    assert_eq!(parts(&mut app), plain + 1);
    click(&mut app);
    assert!(!app.shows("Flat face"));
    assert_eq!(parts(&mut app), plain);

    point_at(&mut app, FRONT);
    click(&mut app);
    assert!(says(&mut app, "0.8000"));
    for icon in [Icon::Field, Icon::Solid] {
        app.enter(icon);
    }
    assert!(!says(&mut app, "0.8000"), "the mode starts afresh");
}

/// The upper half of the egg is cut off, which leaves a flat face with a radius of 0.6.
#[tag(export)]
#[test]
fn faces_can_be_selected_before_there_is_a_solid() {
    let mut app = solid_of(
        &EGG.replace("return", "return max(p.y,")
            .replace("0.6);", "0.6));"),
    );
    assert_eq!(wait(&mut app).1, [(FreeShape, 1)]);
    point_at(&mut app, Vec3::new(0.0, 0.0, 0.1));
    click(&mut app);
    app.settle();
    assert!(app.shows("Flat face  ·  area 1.131"));
    // This is on the round part, which has no face.
    point_at(&mut app, Vec3::new(0.0, -0.1, 0.5787));
    click(&mut app);
    app.settle();
    assert!(!app.shows("Flat face  ·  area 1.131"));
}

/// The model is drawn much smaller than it is. The pointer rests beside it while the solid is made, and
/// would be on it if it were as large as it is.
#[tag(export)]
#[test]
fn a_new_solid_is_not_pointed_at_from_beside_it() {
    let large = BOX.replace("0.5, 0.4, 0.3", "10.0, 8.0, 6.0");
    let first = Some(First::Blank { size: 40.0 });
    let mut app = TestApp::rendering(first, complete_render_plugin());
    add_script(&mut app, &large);
    app.enter(Icon::Solid);
    wait(&mut app);
    point_at(&mut app, Vec3::new(13.0, 0.0, 0.0));
    let plain = parts(&mut app);

    add_script(&mut app, &large);
    app.run_until(|app| found(app).is_none());
    while found(&app).is_none() {
        app.frame();
    }
    for _ in 0..3 {
        assert_eq!(parts(&mut app), plain);
        app.frame();
    }
}

/// The list has the same button as for the mesh, but is there at first.
#[tag(export)]
#[test]
fn the_list_can_be_put_away() {
    let mut app = solid_of(EGG);
    wait(&mut app);
    assert!(app.shows(FreeShape.name()));
    app.click(Icon::Problems.glyph());
    assert!(!app.shows(FreeShape.name()));
    app.click(Icon::Problems.glyph());
    assert!(app.shows(FreeShape.name()));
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
    assert!(
        app.app
            .world()
            .resource::<ExportedTools>()
            .problems
            .is_none()
    );

    app.enter(Icon::Solid);
    wait(&mut app);
    assert!(app.shows(SOLID));
    assert_eq!(*app.app.world().resource::<Mode>(), Mode::Solid);
}

/// The corner of the view says why there can be no solid.
#[tag(export)]
#[test]
fn a_model_that_cannot_have_a_solid_says_why() {
    let mut app = solid_of(FULL);
    assert!(failure(&mut app).contains("no surface"));

    let first = Some(First::File(cow()));
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    app.run_until(|app| app.shows(Icon::Solid.glyph()));
    app.enter(Icon::Solid);
    assert!(failure(&mut app).contains("imported mesh"));
}
