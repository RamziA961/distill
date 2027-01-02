//! Tests that need the steps to run, and therefore a GPU.

mod agents;
mod exported;
mod picture;
mod resolution;
mod solid;
mod views;

use super::*;
use distill_bevy::PipelineStatus;
use distill_protocol::{
    Command, LengthUnit, MeasureParams, MeshFormat, NewValue, Outcome, ValueUnit,
};

use crate::{
    command,
    files::scripted::{answer_next, suggested},
    object::Actor,
    output::{AgentExports, Exported},
    view::camera::orbit::OrbitCamera,
};
use test_tag::tag;

const SAVED: &str = "Saved ball.stl";

/// Runs the app until it shows `label`.
fn wait_for(app: &mut TestApp, label: &str) {
    app.run_until(|app| app.shows(label));
}

#[tag(export)]
#[test]
fn exports_are_written_and_give_notice_for_a_while() {
    let dir = folder("export");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    app.click("Export");
    answer_next(Some(dir.join("ball.stl")));
    app.click("Export STL…");
    wait_for(&mut app, SAVED);
    // The file has a header, and 50 bytes for each triangle.
    let written = std::fs::metadata(dir.join("ball.stl")).unwrap().len();
    assert!(written > 84 + 50 * 1000, "{written} bytes");

    app.run_until(|app| !app.shows(SAVED));

    app.click("Export");
    app.click("PNG slices");
    answer_next(Some(dir.join("ball.zip")));
    app.click("Export slices…");
    assert!(suggested().is_some_and(|name| name.ends_with("_occ.zip")));
    wait_for(&mut app, "Saved ball.zip");
    let slices = std::fs::File::open(dir.join("ball.zip")).unwrap();
    assert!(zip::ZipArchive::new(slices).unwrap().len() > 50);
    std::fs::remove_dir_all(dir).unwrap();
}

/// What the camera looks at, once it has stopped moving.
fn target(app: &mut TestApp) -> Vec3 {
    let mut still = 0;
    let mut last = None;
    while still < 5 {
        app.frame();
        let mut cameras = app.app.world_mut().query::<&OrbitCamera>();
        let now = *cameras.single(app.app.world()).unwrap();
        still = if last == Some(now) { still + 1 } else { 0 };
        last = Some(now);
    }
    last.unwrap().target
}

/// Adds a step with this `script`.
fn add_script(app: &mut TestApp, script: &str) {
    let step = Command::AddStep {
        name: None,
        script: Some(script.to_string()),
        built_in: None,
        ready_made: None,
    };
    command::run(app.app.world_mut(), step).unwrap();
}

/// Adds a step that makes a tube longer than the box. Its mesh is open where the box cuts it off.
fn add_cut_off(app: &mut TestApp) {
    add_script(
        app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p.xz) - 0.1; }",
    );
}

/// The notice of what was saved warns that its mesh is not a clean solid, and the next notice
/// replaces it.
#[tag(export)]
#[test]
fn a_saved_mesh_that_is_not_a_clean_solid_gives_a_warning() {
    const WARNING: &str = "The mesh is not a clean solid";
    // The box also cuts the tube off, which the same notice says.
    let with_cut = format!("{WARNING}\nCut off at -y, +y");
    let dir = folder("export-not-solid");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_cut_off(&mut app);
    let export = |app: &mut TestApp| {
        app.click("Export");
        answer_next(Some(dir.join("ball.stl")));
        app.click("Export STL…");
    };
    export(&mut app);
    wait_for(&mut app, &with_cut);
    assert!(app.shows(SAVED));

    command::run(app.app.world_mut(), Command::Undo).unwrap();
    add_step(&mut app);
    export(&mut app);
    app.run_until(|app| app.shows(SAVED) && !app.shows(&with_cut));
    assert!(!app.shows(WARNING));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The file is not written once the export is cancelled, and the panel can be used again.
#[tag(export)]
#[test]
fn an_export_with_sharp_edges_can_be_cancelled() {
    let dir = folder("export-cancelled");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    app.click("Export");
    app.click_in(app.lists_of("Standard")[0]);
    app.click("Sharp edges");
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    // The steps of a new object still have to run, so the export waits for them first.
    add_step(&mut app);
    app.click("Export");
    answer_next(Some(dir.join("ball.stl")));
    app.click("Export STL…");
    wait_for(&mut app, "Cancel");
    app.click("Cancel");
    assert!(app.shows("Export STL…") && !app.shows("Cancel"));
    app.run_until(|app| {
        let mut statuses = app.app.world_mut().query::<&PipelineStatus>();
        (statuses.iter(app.app.world())).all(PipelineStatus::is_settled)
    });
    assert!(!dir.join("ball.stl").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// The window goes on drawing while an agent's export is under way.
#[tag(export)]
#[test]
fn an_agents_export_goes_on_in_the_background() {
    let dir = folder("export-agent");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    let export = Command::ExportMesh {
        dir: Some(dir.clone()),
        name: Some("ball".into()),
        format: None,
        sharp_edges: false,
        overwrite: false,
    };
    let start =
        |app: &mut TestApp| command::run_by(app.app.world_mut(), export.clone(), Actor::Agent);
    let result = |app: &TestApp, number| {
        let exports = app.app.world().resource::<AgentExports>();
        exports.result(number).map(|exported| exported.cloned())
    };
    let early = start(&mut app).unwrap_err();
    assert!(early.is_not_ready(), "the steps have not run: {early}");
    run_steps(&mut app);
    assert_eq!(start(&mut app), Ok(Outcome::Exporting { export: 0 }));
    assert_eq!(result(&app, 0), Ok(None), "it is under way");
    assert!(start(&mut app).unwrap_err().is_not_ready(), "one at a time");
    app.run_until(|app| result(app, 0) != Ok(None));
    let Ok(Some(Exported::Files { files, meshes, .. })) = result(&app, 0) else {
        panic!("{:?}", result(&app, 0));
    };
    assert_eq!(files, [dir.join("ball.stl")]);
    assert!(matches!(&meshes[..], [mesh] if mesh.solid && mesh.parts == 1));
    assert!(result(&app, 1).is_err(), "it was never started");

    // The agent can replace its own file, but not once someone else has changed it.
    assert_eq!(start(&mut app), Ok(Outcome::Exporting { export: 1 }));
    app.run_until(|app| result(app, 1) != Ok(None));
    assert!(result(&app, 1).is_ok());
    std::fs::write(&files[0], "someone else's").unwrap();
    assert_eq!(start(&mut app), Ok(Outcome::Exporting { export: 2 }));
    app.run_until(|app| result(app, 2) != Ok(None));
    let refused = result(&app, 2).unwrap_err().to_string();
    assert!(refused.contains("has changed"), "{refused}");

    // An agent that asks while the app closes hears how its export ended.
    assert_eq!(start(&mut app), Ok(Outcome::Exporting { export: 3 }));
    app.app.world_mut().write_message(AppExit::Success);
    app.app.update();
    let closed = result(&app, 3).unwrap_err().to_string();
    assert!(!closed.contains("No export"), "{closed}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Three blurs in a row would keep the GPU busy for minutes. distill must not wait for that when it
/// closes.
#[tag(export)]
#[test]
fn closing_does_not_wait_for_a_mesh_with_sharp_edges() {
    let dir = folder("export-closed");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    let blur = "import distill::script::blur;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 0.05); }";
    for _ in 0..3 {
        let step = Command::AddStep {
            name: None,
            script: Some(blur.to_string()),
            built_in: None,
            ready_made: None,
        };
        command::run(app.app.world_mut(), step).unwrap();
    }
    let export = Command::ExportMesh {
        dir: Some(dir.clone()),
        name: Some("ball".into()),
        format: None,
        sharp_edges: true,
        overwrite: false,
    };
    run_steps(&mut app);
    command::run_by(app.app.world_mut(), export, Actor::Agent).unwrap();
    // The mesh is being made by now.
    let started = Instant::now();
    app.run_until(|_| started.elapsed() > Duration::from_secs(2));

    let closing = Instant::now();
    app.app.world_mut().write_message(AppExit::Success);
    app.app.update();
    assert!(closing.elapsed() < Duration::from_secs(5));
    let exports = app.app.world().resource::<AgentExports>();
    let closed = exports.result(0).unwrap_err().to_string();
    assert!(closed.contains("closed first"), "{closed}");
    assert!(!dir.join("ball.stl").exists());
}

/// Without this, the window would stay empty and never say why.
#[tag(voxelize)]
#[test]
fn a_gpu_that_cannot_hold_fields_is_told_when_an_object_is_opened() {
    let render = RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
            // Bevy asks for some features by default, whatever is disabled.
            features: default(),
            disabled_features: Some(distill_gpu::SDF_FEATURE),
            ..default()
        })),
        ..default()
    };
    let app = TestApp::rendering(Some(First::File(cow())), render);
    let title = format!("Could not open {}", cow().display());
    assert!(app.shows(&title), "{:#?}", app.drawn());
}

/// The corners of the triangles of the exported mesh at `path`.
fn corners(path: &Path) -> Vec<Vec3> {
    let bytes = std::fs::read(path).unwrap();
    let mesh = match path.extension().unwrap().to_str().unwrap() {
        "stl" => distill_core::TriangleMesh::read_stl(&bytes),
        "obj" => distill_core::TriangleMesh::read_obj(str::from_utf8(&bytes).unwrap()),
        _ => distill_core::TriangleMesh::read_gltf(&bytes, |_| unreachable!()),
    };
    mesh.unwrap().positions
}

/// The size of the exported mesh at `path`.
fn mesh_size(path: &Path) -> Vec3 {
    let positions = corners(path);
    let bounds = (positions.into_iter()).fold(distill_core::Aabb::EMPTY, distill_core::Aabb::grow);
    bounds.extent()
}

/// Exports the model as `name` in `dir`, and returns the file.
fn export(app: &mut TestApp, dir: &Path, name: &str, format: MeshFormat) -> PathBuf {
    let export = Command::ExportMesh {
        dir: Some(dir.to_path_buf()),
        name: Some(name.into()),
        format: Some(format),
        sharp_edges: false,
        overwrite: true,
    };
    command::run(app.app.world_mut(), export).unwrap();
    dir.join(name).with_extension(format.extension())
}

/// The size, given in centimetres here, changes what is exported and what the window shows, but
/// not the model.
#[tag(export)]
#[test]
fn a_model_with_a_size_is_exported_in_the_unit_of_the_format() {
    let dir = folder("export-size");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    let before = volume(&mut app);
    let export_stl =
        |app: &mut TestApp, name: &str| mesh_size(&export(app, &dir, name, MeshFormat::Stl));
    let units = export_stl(&mut app, "units");

    let resize = |size, side| Command::SetSize {
        size,
        unit: Some(LengthUnit::Centimetres),
        side,
    };
    let tall = resize(Some(8.0), Some(distill_protocol::Side::Y));
    app.run_until(|app| command::run(app.app.world_mut(), tall.clone()).is_ok());
    let millimetres = export_stl(&mut app, "millimetres");
    assert!((millimetres.y - 80.0).abs() < 0.5, "{millimetres}");
    for (format, tall) in [(MeshFormat::Obj, 8.0), (MeshFormat::Gltf, 0.08)] {
        let size = mesh_size(&export(&mut app, &dir, "other", format));
        assert!((size.y / tall - 1.0).abs() < 0.01, "{format:?}: {size}");
    }
    let grown = millimetres / units;
    assert!(grown.abs_diff_eq(Vec3::splat(grown.y), 1e-2), "{grown}");
    assert_eq!(volume(&mut app), before, "the model stays in model units");
    let measured = app.app.world_mut();
    let measured =
        measured.run_system_cached_with(crate::measure::measure, MeasureParams::default());
    let size = measured.unwrap().unwrap().size.unwrap();
    let size = 10.0 * Vec3::new(size.x, size.y, size.z);
    assert!(size.abs_diff_eq(millimetres, 0.5), "{size} {millimetres}");

    let in_top_bar = |app: &mut TestApp| {
        let drawn = app.drawn();
        drawn.query_all_by_label_contains(" cm").count() > 0
    };
    app.run_until(in_top_bar);

    app.click("Export");
    app.run_until(|app| app.shows("Change"));
    app.click("Change");
    app.run_until(|app| app.shows("Remove size"));
    // The numbers that are typed have to survive being stored and shown again in each frame.
    app.press(egui::Key::Tab, egui::Modifiers::NONE);
    for typed in ["1", "2", ".", "3", "7"] {
        app.send(egui::Event::Text(typed.into()));
        app.frame();
    }
    app.press(egui::Key::Enter, egui::Modifiers::NONE);
    app.run_until(|app| !app.shows("Remove size"));
    app.settle();
    let typed = export_stl(&mut app, "typed");
    assert!((typed.x - 123.7).abs() < 0.01, "{typed}");

    app.run_until(|app| app.shows("Change"));
    app.click("Change");
    app.run_until(|app| app.shows("Remove size"));
    // Enter on the list of units opens the list, and does not set the size.
    for _ in 0..4 {
        app.press(egui::Key::Tab, egui::Modifiers::NONE);
    }
    app.press(egui::Key::Enter, egui::Modifiers::NONE);
    app.run_until(|app| app.shows("inches"));
    assert!(app.shows("Remove size"));
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    app.settle();
    app.click("Remove size");
    app.settle();
    assert!(app.shows("Size") && !in_top_bar(&mut app));
    assert_eq!(export_stl(&mut app, "units-again"), units);

    let wrong = resize(Some(0.0), None);
    assert!(command::run(app.app.world_mut(), wrong).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A wall that is 2 mm thick stays so in the exported file, however large the model is. While
/// the model has no size, a model unit is a millimetre.
#[tag(export)]
#[test]
fn a_wall_in_millimetres_keeps_its_thickness_when_the_size_changes() {
    let dir = folder("export-wall");
    let mut app = with_step("length(p) - 0.5", "hollow", &[]);
    let set = Command::SetValue {
        values: vec![NewValue {
            step: Some(1),
            module: None,
            name: "thickness".into(),
            value: Some(2.0),
            unit: Some(ValueUnit::Real(LengthUnit::Millimetres)),
        }],
    };
    command::run(app.app.world_mut(), set).unwrap();
    // The ball's radius is only half a unit, so a wall of two units fills it.
    let filled = volume(&mut app);
    let ball = std::f32::consts::PI / 6.0;
    assert!((filled / ball - 1.0).abs() < 3e-3, "{filled} {ball}");

    for diameter in [50.0, 100.0] {
        let resize = Command::SetSize {
            size: Some(diameter),
            unit: None,
            side: None,
        };
        app.run_until(|app| command::run(app.app.world_mut(), resize.clone()).is_ok());
        volume(&mut app);
        let file = export(&mut app, &dir, "ball", MeshFormat::Stl);
        let radii = corners(&file).into_iter().map(Vec3::length);
        let (inner, outer) = radii.fold((f32::MAX, 0.0_f32), |(inner, outer), radius| {
            (inner.min(radius), outer.max(radius))
        });
        assert!((2.0 * outer - diameter).abs() < 0.1, "{outer} {diameter}");
        let wall = outer - inner;
        assert!((wall - 2.0).abs() < 0.05, "{wall} mm at {diameter} mm");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Without a size, a length of 2 mm is two model units, which is more than half of this cow. The
/// size can still be set, and the cow is there again.
#[tag(export)]
#[test]
fn a_size_can_be_set_when_a_real_length_leaves_nothing_of_the_mesh() {
    let first = Some(First::File("assets/models/cow.obj".into()));
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    let script = "@unit(mm) override inwards: f32 = 2.0;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d + inwards; }";
    let shrink = Command::AddStep {
        name: None,
        script: Some(script.to_string()),
        built_in: None,
        ready_made: None,
    };
    app.run_until(|app| command::run(app.app.world_mut(), shrink.clone()).is_ok());
    assert_eq!(volume(&mut app), 0.0);
    let resize = Command::SetSize {
        size: Some(90.0),
        unit: None,
        side: None,
    };
    app.run_until(|app| command::run(app.app.world_mut(), resize.clone()).is_ok());
    assert!(volume(&mut app) > 0.0);
}

/// Each example runs without a failing step, and gives one part of about the size it was made
/// for.
#[tag(ready_made)]
#[test]
fn every_example_makes_a_model() {
    for example in &crate::object::examples::EXAMPLES {
        let mut app = TestApp::rendering(None, crate::gpu::render_plugin());
        app.app
            .world_mut()
            .write_message(crate::ui::object_window::OpenExample(example));
        // The steps start on a field of the empty work box, which takes some frames to make.
        app.run_until(|app| {
            let world = app.app.world_mut();
            let mut models = world.query::<(&distill_bevy::SdfData, &PipelineStatus)>();
            models.iter(world).next().is_some()
        });
        assert!(volume(&mut app) > 0.0, "{}", example.name);
        let world = app.app.world_mut();
        let mut statuses = world.query::<&PipelineStatus>();
        let status = statuses.single(world).unwrap();
        assert!(status.error().is_none(), "{}: {status:?}", example.name);
        let params = MeasureParams {
            shape: true,
            ..default()
        };
        let measured = world.run_system_cached_with(crate::measure::measure, params);
        let measured = measured.unwrap().unwrap();
        let size = measured.size.expect("it has a size");
        let longest = size.x.max(size.y).max(size.z);
        assert!(
            (50.0..200.0).contains(&longest),
            "{}: {longest}",
            example.name
        );
        let pieces = measured.shape.unwrap().piece_count;
        // The gears turn, so they do not touch each other.
        let expected = if example.name == "planetary_gears" {
            6
        } else {
            1
        };
        assert_eq!(pieces, expected, "{}", example.name);
    }
}

/// A ground plane has no end, so it is cut off at the sides of the grid.
#[tag(export)]
#[test]
fn what_may_be_wrong_with_the_model_is_said_before_exporting() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    let plane = Command::AddStep {
        name: None,
        script: Some("fn sdf(p: vec3<f32>, d: f32) -> f32 { return p.y; }".to_string()),
        built_in: None,
        ready_made: None,
    };
    command::run(app.app.world_mut(), plane).unwrap();
    // The steps have not run yet, so the panel cannot know. The notice after saving says it.
    let dir = folder("export-warnings");
    app.click("Export");
    answer_next(Some(dir.join("ball.stl")));
    app.click("Export STL…");
    wait_for(&mut app, SAVED);
    let warnings = |app: &TestApp| {
        let drawn = app.drawn();
        drawn.query_all_by_label_contains("Cut off at").count()
    };
    assert_eq!(warnings(&app), 2, "in the 3D view and in the notice");
    std::fs::remove_dir_all(dir).unwrap();

    app.run_until(|app| warnings(app) == 1);
    app.click("Export");
    assert_eq!(warnings(&app), 2, "in the 3D view and in the panel");
    assert!(!app.drawn().get_by_label("Export STL…").0.is_disabled());
}

/// The model stays as it was, which the window says. It cannot be exported as if it were new, and a
/// size cannot be set from it.
#[tag(export)]
#[test]
fn a_model_with_a_broken_step_is_not_exported_or_sized() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    let add = |script: &str| Command::AddStep {
        name: Some("ball".to_string()),
        script: Some(script.to_string()),
        built_in: None,
        ready_made: None,
    };
    let ball = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 0.5; }";
    command::run(app.app.world_mut(), add(ball)).unwrap();
    app.run_until(|app| {
        let world = app.app.world_mut();
        let mut statuses = world.query::<&PipelineStatus>();
        statuses.iter(world).any(PipelineStatus::is_settled)
    });
    let before = volume(&mut app);
    assert!(before > 0.0);

    let wrong = ball.replace("0.5;", "0.6 +;");
    let change = Command::SetScript {
        step: 0,
        script: wrong,
    };
    command::run(app.app.world_mut(), change).unwrap();
    app.run_until(|app| {
        let drawn = app.drawn();
        let said = drawn.query_all_by_label_contains("Showing the last working model: step 1");
        said.count() > 0
    });
    assert_eq!(volume(&mut app), before);
    let resize = Command::SetSize {
        size: Some(100.0),
        unit: None,
        side: None,
    };
    let refused = command::run(app.app.world_mut(), resize).unwrap_err();
    assert!(refused.to_string().contains("Step 1 (ball) has an error"));
    let dir = folder("broken-step");
    app.click("Export");
    answer_next(Some(dir.join("ball.stl")));
    app.click("Export STL…");
    app.run_until(|app| {
        let drawn = app.drawn();
        let refused = drawn.query_all_by_label_contains("Step 1 (ball) has an error");
        refused.count() > 0
    });
    assert!(!dir.join("ball.stl").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Two steps take a size from one module, so setting it changes both, and undoing it takes both back.
/// The module is saved with the object.
#[tag(modules)]
#[test]
fn steps_share_a_module_that_is_saved_with_the_object() {
    let step = |shape: &str| {
        let script = format!(
            "import object::sizes::side;\n\
             import distill::sdf::box;\n\
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {shape}; }}"
        );
        serde_json::json!({ "command": "add_step", "script": script }).to_string()
    };
    let module =
        r#"{"command": "add_module", "name": "sizes", "text": "override side: f32 = 0.5;"}"#;
    let set = r#"{"command": "set_value",
        "values": [{"module": "sizes", "name": "side", "value": 0.4}]}"#;
    let mut app = TestApp::rendering(
        Some(First::Blank { size: 2.0 }),
        crate::gpu::render_plugin(),
    );
    // A box with half as wide a box cut out of it.
    let outer = step("box(p, vec3<f32>(side))");
    let inner = step("max(d, -box(p, vec3<f32>(side * 0.5)))");
    run_all(&mut app, &[module, &outer, &inner]);
    let expected = |side: f32| (2.0 * side).powi(3) - side.powi(3);
    let is = |volume: f32, side| (volume / expected(side) - 1.0).abs() < 0.02;
    let large = volume(&mut app);
    assert!(is(large, 0.5), "{large}");
    run_all(&mut app, &[set]);
    let small = volume(&mut app);
    assert!(is(small, 0.4), "{small}");
    run_all(&mut app, &[r#"{"command": "undo"}"#]);
    assert_eq!(volume(&mut app), large);

    let dir = folder("modules");
    let path = dir.join("frame.distill");
    let save = Command::Save {
        path: Some(path.clone()),
        overwrite: true,
    };
    command::run(app.app.world_mut(), save).unwrap();
    let mut app = TestApp::rendering(Some(First::File(path)), crate::gpu::render_plugin());
    assert_eq!(volume(&mut app), large);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Adds the ready-made step with the title `title` from the window, once the model has been
/// measured.
fn add_ready_made(app: &mut TestApp, title: &str) {
    app.click(ADD);
    // The step may be further down than the window shows.
    app.send(egui::Event::Text(title.to_string()));
    app.settle();
    app.click(title);
    app.run_until(|app| !app.shows(SCRIPT));
    app.settle();
}

/// Runs the app until there is a model and every step has run.
fn run_steps(app: &mut TestApp) {
    // It takes a frame for a change to be noticed.
    app.settle();
    app.run_until(|app| {
        let world = app.app.world_mut();
        let mut statuses = world.query::<&PipelineStatus>();
        // The mesh may still be loading, and there is no model until then.
        (statuses.iter(world)).next().is_some()
            && statuses.iter(world).all(PipelineStatus::is_settled)
    });
}

/// The volume of the model, once every step has run.
fn volume(app: &mut TestApp) -> f32 {
    run_steps(app);
    let params = MeasureParams {
        volume: true,
        ..default()
    };
    let world = app.app.world_mut();
    let measured = world.run_system_cached_with(crate::measure::measure, params);
    measured.unwrap().unwrap().volume.unwrap()
}

/// The distance from each of `points` to the surface, once every step has run.
fn distances(app: &mut TestApp, points: Vec<[f32; 3]>) -> Vec<f32> {
    volume(app);
    let params = MeasureParams {
        points,
        ..default()
    };
    let world = app.app.world_mut();
    let measured = world.run_system_cached_with(crate::measure::measure, params);
    measured.unwrap().unwrap().distances
}

/// Adds each ready-made step to a ball, with its initial values, and compares the volume with
/// one computed by hand.
#[tag(ready_made, slow)]
#[test]
fn ready_made_steps_do_what_they_say_to_a_ball() {
    use std::f32::consts::PI;

    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    let ball = 4.0 / 3.0 * PI * 0.5_f32.powi(3);
    let near = |volume: f32, expected: f32| (volume - expected).abs() < 0.003 * ball;
    let start = volume(&mut app);
    assert!(near(start, ball), "{start} is not {ball}");

    // The wall is 2% of the ball's size, which is 0.02. The cut at the bottom is 2% of its
    // height.
    let shell = ball - 4.0 / 3.0 * PI * 0.48_f32.powi(3);
    let cap = PI * 0.02_f32.powi(2) * (1.5 - 0.02) / 3.0;
    let mut add = |title: &str| {
        add_ready_made(&mut app, title);
        volume(&mut app)
    };
    let hollowed = add("Hollow");
    assert!(near(hollowed, shell), "{hollowed} is not {shell}");
    // The hole is 3% of the ball's size and goes through that wall, and nothing else is removed.
    let drilled = hollowed - add("Drain hole");
    let hole = PI * 0.03_f32.powi(2) * 0.02;
    assert!(
        (drilled - hole).abs() < 0.2 * hole,
        "{drilled} is not {hole}"
    );

    for (title, expected) in [
        ("Flat base", ball - cap),
        ("Cut", ball / 2.0),
        ("Twist", ball),
        ("Offset", 4.0 / 3.0 * PI * 0.52_f32.powi(3)),
        // These work around the middle of the ball. They do not change its volume, or only very
        // slightly.
        ("Mirror", ball),
        ("Bend", ball),
        ("Smooth", ball),
    ] {
        let first = Some(First::Blank { size: 2.0 });
        let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
        add_step(&mut app);
        add_ready_made(&mut app, title);
        let volume = volume(&mut app);
        assert!(
            near(volume, expected),
            "{title}: {volume} is not {expected}"
        );
    }
}

/// The box around the model, once every step has run.
fn bounds(app: &mut TestApp) -> [[f32; 3]; 2] {
    volume(app);
    let params = MeasureParams {
        extents: vec![default()],
        ..default()
    };
    let world = app.app.world_mut();
    let measured = world.run_system_cached_with(crate::measure::measure, params);
    let bounds = measured
        .unwrap()
        .unwrap()
        .extents
        .remove(0)
        .expect("there is a solid");
    [bounds.min, bounds.max]
}

/// The app with `shape` as its model and the step `ready_made` added to it, with `values` set in
/// that step.
fn with_step(shape: &str, ready_made: &str, values: &[(&str, f64)]) -> TestApp {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    let add = |script: Option<String>, ready_made: Option<String>| Command::AddStep {
        name: None,
        script,
        built_in: None,
        ready_made,
    };
    let script = format!(
        "import distill::sdf::{{box, cylinder, ellipsoid}};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {shape}; }}"
    );
    command::run(app.app.world_mut(), add(Some(script), None)).unwrap();
    let ready_made = add(None, Some(ready_made.to_string()));
    app.run_until(|app| command::run(app.app.world_mut(), ready_made.clone()).is_ok());
    app.settle();
    let values = values.iter().map(|&(name, value)| NewValue {
        step: Some(1),
        module: None,
        name: name.to_string(),
        value: Some(value),
        unit: None,
    });
    let set = Command::SetValue {
        values: values.collect(),
    };
    command::run(app.app.world_mut(), set).unwrap();
    app
}

/// Checks each side of the box around the model.
fn assert_bounds(app: &mut TestApp, expected: [[f32; 3]; 2], what: &str) {
    let found = bounds(app);
    let sides = found.iter().flatten().zip(expected.iter().flatten());
    for (found_at, expected_at) in sides {
        let off = (found_at - expected_at).abs();
        assert!(off < 0.01, "{what}: {found:?} is not {expected:?}");
    }
}

/// A bar that is 1.6 long and 0.2 thick is bent by a quarter turn, along each axis.
#[tag(ready_made, slow)]
#[test]
fn a_bent_bar_is_an_arc_as_long_as_it_was() {
    use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    // The corners of the bar's ends are an eighth of a turn from its middle.
    let radius = 1.6 / FRAC_PI_2;
    let far = (radius + 0.1) * FRAC_1_SQRT_2;
    let up = radius - (radius - 0.1) * FRAC_1_SQRT_2;
    for (along, bar, [min, max]) in [
        (0.0, "0.8, 0.1, 0.1", [[-far, -0.1, -0.1], [far, up, 0.1]]),
        (1.0, "0.1, 0.8, 0.1", [[-0.1, -far, -0.1], [0.1, far, up]]),
        (2.0, "0.1, 0.1, 0.8", [[-0.1, -0.1, -far], [0.1, up, far]]),
    ] {
        let shape = format!("box(p, vec3<f32>({bar}))");
        let mut app = with_step(&shape, "bend", &[("along", along)]);
        assert_bounds(&mut app, [min, max], bar);
        let volume = volume(&mut app);
        assert!((volume - 0.064).abs() < 0.001, "{bar}: {volume}");
    }
    let shape = "box(p, vec3<f32>(0.8, 0.1, 0.1))";
    let mut app = with_step(shape, "bend", &[("turn", -f64::from(FRAC_PI_2))]);
    let down = [[-far, -up, -0.1], [far, 0.1, 0.1]];
    assert_bounds(&mut app, down, "the other way");
    let mut app = with_step(shape, "bend", &[("turn", 0.0)]);
    assert_bounds(&mut app, [[-0.8, -0.1, -0.1], [0.8, 0.1, 0.1]], "straight");
}

/// The faces stay where they are, and the edges lose a little.
#[tag(ready_made)]
#[test]
fn smoothing_rounds_edges_and_leaves_faces() {
    let mut app = with_step("box(p, vec3<f32>(0.5))", "smooth", &[("reach", 0.1)]);
    assert_bounds(&mut app, [[-0.5; 3], [0.5; 3]], "a cube");
    let volume = volume(&mut app);
    assert!((0.97..0.995).contains(&volume), "{volume}");
}

/// The side that the direction points to is kept, and its reflection replaces the other side.
#[tag(ready_made)]
#[test]
fn a_mirror_keeps_the_side_it_points_to() {
    let shape = "box(p - vec3<f32>(0.1, 0.0, 0.0), vec3<f32>(0.5, 0.3, 0.2))";
    for (direction, reach) in [(1.0, 0.4), (-1.0, 0.6)] {
        let values = [("x", 0.2), ("direction_x", direction)];
        let mut app = with_step(shape, "mirror", &values);
        let expected = [[0.2 - reach, -0.3, -0.2], [0.2 + reach, 0.3, 0.2]];
        assert_bounds(&mut app, expected, "mirrored");
    }
}

/// How far a pattern raises the surface of a ball on average, as a fraction of its depth, with
/// the initial values.
#[tag(ready_made, patterns, slow)]
#[test]
fn surfaces_are_raised_by_their_pattern() {
    use std::f32::consts::PI;

    let ball = 4.0 / 3.0 * PI * 0.5_f32.powi(3);
    let area = PI;
    // For the four-sided point and the wave, this is the middle of their heights. For the
    // others, it is between the extremes.
    for (step, mean, within) in [
        ("knurl", 1.0 / 3.0, 0.05),
        ("ripples", 0.5, 0.05),
        ("hexagons", 0.6, 0.35),
        ("scales", 0.5, 0.4),
        ("weave", 0.5, 0.4),
        ("leather", 0.5, 0.4),
        ("wood", 0.5, 0.2),
        ("noise", 0.5, 0.2),
    ] {
        let mut app = with_step("length(p) - 0.5", step, &[]);
        let depth = if step == "noise" { 0.02 } else { 0.012 };
        let raised = (volume(&mut app) - ball) / (depth * area);
        assert!((raised - mean).abs() < within, "{step}: {raised}");
        let [min, _] = bounds(&mut app);
        let moved = min.iter().any(|side| (side + 0.5).abs() > 0.1 * depth);
        assert!(moved, "{step}: {min:?}");
    }
}

/// The wall of a hollow model must not get thinner anywhere, even though its inside is textured
/// too.
#[tag(ready_made, patterns)]
#[test]
fn noise_makes_no_holes_in_a_wall() {
    let shell = "max(length(p) - 0.5, 0.48 - length(p))";
    let mut app = with_step(shell, "noise", &[("depth", 0.04)]);
    volume(&mut app);
    let across = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.6, 0.8, 0.0],
        [0.0, -0.6, 0.8],
    ];
    let distances = distances(
        &mut app,
        across
            .map(|way| way.map(|along: f32| 0.49 * along))
            .to_vec(),
    );
    assert!(distances.iter().all(|d| *d < -0.008), "{distances:?}");
}

/// The result has its wall, and the right amount of fill in the ball inside that wall.
#[tag(ready_made, lattice, slow)]
#[test]
fn a_lattice_fills_a_ball_within_its_wall() {
    use std::f32::consts::PI;

    let ball = |radius: f32| 4.0 / 3.0 * PI * radius.powi(3);
    let (wall, across) = (0.02_f32, 0.015_f32 / 0.15);
    // These are values for each cube with a side of 1. One is the total length of the rods,
    // minus a little for where they cross and would be counted more than once. The other is the
    // area of the walls.
    let rods = |long: f32, once: f32| once * long * PI * (across / 2.0).powi(2);
    for (fill, part) in [
        (0.0, rods(4.0 * 3.0_f32.sqrt(), 0.91)),
        (1.0, rods(3.0, 0.95)),
        (2.0, rods(12.0 * 2.0_f32.sqrt(), 0.85)),
        (3.0, 3.0915 * across),
        (4.0, 1.0 - (1.0 - across).powi(2)),
    ] {
        let mut app = with_step("length(p) - 0.5", "lattice", &[("fill", fill)]);
        let filled = volume(&mut app) - (ball(0.5) - ball(0.5 - wall));
        let expected = part * ball(0.5 - wall);
        let off = (filled / expected - 1.0).abs();
        assert!(off < 0.05, "{fill}: {filled} is not {expected}");
        let [min, max] = bounds(&mut app);
        assert!(min.iter().all(|side| (side + 0.5).abs() < 0.005), "{min:?}");
        assert!(max.iter().all(|side| (side - 0.5).abs() < 0.005), "{max:?}");
    }
}

/// The strands take the right share of the ball's surface. They all have the thickness that was
/// set, except where they meet, and there is nothing behind them.
#[tag(ready_made, patterns, slow)]
#[test]
fn a_web_is_strands_along_the_surface() {
    use std::f32::consts::PI;

    // These are for cells with a size of 1. They were computed separately, from points scattered
    // over a plane.
    for (rounding, strands) in [(0.0, 0.0524), (0.5, 0.0633), (1.0, 0.0851)] {
        let values = [("cell", 0.1), ("thickness", 0.018), ("rounding", rounding)];
        let mut app = with_step("length(p) - 0.5", "voronoi_web", &values);
        let expected = strands * 0.1 * 4.0 * PI * (0.5_f32 - 0.009).powi(2);
        let found = volume(&mut app);
        let off = (found / expected - 1.0).abs();
        assert!(off < 0.1, "{rounding}: {found}, not {expected}");
        let [min, max] = bounds(&mut app);
        assert!(min.iter().all(|side| (side + 0.5).abs() < 0.005), "{min:?}");
        assert!(max.iter().all(|side| (side - 0.5).abs() < 0.005), "{max:?}");
        assert!(distances(&mut app, vec![[0.0; 3]])[0] > 0.1);
    }
}

/// The field in the middle of a hole must be the real distance to the strands, so that a later
/// step can thicken them and leave the hole open.
#[tag(ready_made, patterns)]
#[test]
fn a_webs_holes_are_not_shallow() {
    let values = [("cell", 0.2), ("thickness", 0.02), ("rounding", 0.0)];
    let mut app = with_step("length(p) - 0.5", "voronoi_web", &values);
    volume(&mut app);
    let round = (0..120).map(|n| {
        let (sin, cos) = (n as f32 * std::f32::consts::TAU / 120.0).sin_cos();
        [0.49 * cos, 0.49 * sin, 0.0]
    });
    let distances = distances(&mut app, round.collect());
    let open = distances.iter().filter(|d| **d > 0.03).count();
    assert!(open > 5, "{open}: {distances:?}");
}

/// This applies along the edges of a box, and everywhere on a rod that is thinner than a hole.
#[tag(ready_made, patterns, slow)]
#[test]
fn a_web_is_closed_where_there_is_no_room_for_a_hole() {
    let along = |place: fn(f32) -> [f32; 3]| (-15..=15).map(|n| place(n as f32 * 0.02)).collect();
    let values = [("cell", 0.2), ("thickness", 0.03)];
    let mut app = with_step("box(p, vec3<f32>(0.5))", "voronoi_web", &values);
    let edge = distances(&mut app, along(|x| [x, 0.49, 0.49]));
    assert!(edge.iter().all(|d| *d < 0.0), "{edge:?}");
    let face = distances(&mut app, along(|x| [x, 0.485, 0.0]));
    assert!(face.iter().any(|d| *d > 0.005), "{face:?}");
    let mut app = with_step("cylinder(p, 0.06, 0.5)", "voronoi_web", &values);
    let rod = distances(&mut app, along(|y| [0.045, y, 0.0]));
    assert!(rod.iter().all(|d| *d < 0.0), "{rod:?}");
}

/// Rods cross at the position that was set for the lattice.
#[tag(ready_made, lattice)]
#[test]
fn a_lattice_starts_from_where_it_is_put() {
    let values = [("x", 0.05), ("y", -0.03), ("z", 0.02)];
    let mut app = with_step("length(p) - 0.5", "lattice", &values);
    let [crossing, middle] = [[0.05, -0.03, 0.02], [0.0; 3]];
    let distances = distances(&mut app, vec![crossing, middle]);
    assert!(
        distances[0] < -0.005 && distances[1] > 0.005,
        "{distances:?}"
    );
}

/// Pointing up, the scales are the same as when they point down, but upside down.
#[tag(ready_made, patterns)]
#[test]
fn the_tips_of_scales_point_the_way_they_are_turned() {
    let at = |tips: f64, y: f32| {
        let values = [("laid", 1.0), ("depth", 0.03), ("tips", tips)];
        let mut app = with_step("cylinder(p, 0.4, 0.45)", "scales", &values);
        distances(&mut app, vec![[0.4, y, 0.0]])[0]
    };
    let (down, up) = (at(0.0, 0.03), at(1.0, -0.03));
    assert!((down - up).abs() < 0.002, "{down} is not {up}");
    let other = at(1.0, 0.03);
    assert!((down - other).abs() > 0.004, "{down} is {other}");
}

/// If a honeycomb is upright, its tubes go from top to bottom without a break.
#[tag(ready_made, patterns)]
#[test]
fn a_honeycombs_tubes_run_the_way_they_are_turned() {
    for (along, open) in [(0.0, 0), (1.0, 1), (2.0, 2)] {
        let values = [("fill", 4.0), ("along", along)];
        let mut app = with_step("box(p, vec3<f32>(0.5))", "lattice", &values);
        volume(&mut app);
        // These go from the centre of the middle tube, by half its length in each direction.
        let points: Vec<_> = (0..3)
            .map(|axis| std::array::from_fn(|i| if i == axis { 0.225 } else { 0.0 }))
            .collect();
        let distances = distances(&mut app, points);
        assert!(
            (distances[open] - 0.0675).abs() < 0.003,
            "{along}: {distances:?}"
        );
        let others = (0..3).filter(|axis| *axis != open);
        assert!(
            others.clone().any(|axis| distances[axis] < 0.0),
            "{along}: {distances:?}"
        );
    }
}

/// If a pattern is wrapped around a cylinder, it is on the side, and the ends stay flat.
#[tag(ready_made, patterns)]
#[test]
fn a_wrapped_pattern_leaves_the_ends_plain() {
    use std::f32::consts::PI;

    let cylinder = "cylinder(p, 0.4, 0.6)";
    let mut app = with_step(cylinder, "knurl", &[("laid", 1.0), ("depth", 0.03)]);
    // The pattern fades out over the rim, and raises it by part of its depth.
    let [min, max] = bounds(&mut app);
    let lifted = (max[1] - 0.6).max(-0.6 - min[1]);
    assert!(lifted < 0.6 * 0.03, "{lifted}");
    let distances = distances(
        &mut app,
        vec![[0.0, 0.6, 0.0], [0.2, 0.6, 0.1], [-0.1, -0.6, 0.25]],
    );
    assert!(distances.iter().all(|d| d.abs() < 0.003), "{distances:?}");
    let plain = PI * 0.4 * 0.4 * 1.2;
    let raised = (volume(&mut app) - plain) / (0.03 * 2.0 * PI * 0.4 * 1.2);
    assert!((raised - 1.0 / 3.0).abs() < 0.06, "{raised}");
}

/// With tapering, each surface pattern covers an egg, and fades to nothing at its tips.
#[tag(ready_made, patterns, slow)]
#[test]
fn a_tapered_pattern_runs_out_at_the_tips() {
    let egg = "ellipsoid(p, vec3<f32>(0.5, 0.7, 0.5))";
    for name in ["knurl", "hexagons", "scales", "weave"] {
        let mut app = with_step(egg, name, &[("laid", 2.0), ("depth", 0.03)]);
        let [min, max] = bounds(&mut app);
        assert!(
            max[1] < 0.704 && min[1] > -0.704,
            "{name}: {min:?} to {max:?}"
        );
        assert!(max[0] > 0.515 && max[0] < 0.535, "{name}: {max:?}");
        let plain = 4.0 / 3.0 * std::f32::consts::PI * 0.5 * 0.5 * 0.7;
        let raised = volume(&mut app) - plain;
        assert!(raised > 0.02 && raised < 0.12, "{name}: {raised}");
    }
}

/// Runs `commands` in order. Each is tried until it is accepted, because some are refused until
/// the model has been measured.
fn run_all(app: &mut TestApp, commands: &[&str]) {
    for asked in commands {
        let asked: Command = serde_json::from_str(asked).unwrap();
        app.run_until(|app| command::run(app.app.world_mut(), asked.clone()).is_ok());
        app.settle();
    }
}

/// The crumbs are removed, and an offset after that does not bring them back.
#[tag(remove_crumbs)]
#[test]
fn crumbs_are_removed_for_good() {
    let crumbs = "min(box(p, vec3<f32>(0.4)), length(p - vec3<f32>(0.6, 0.0, 0.0)) - 0.05)";
    let mut app = with_step(crumbs, "offset", &[("distance", 0.0)]);
    let steps = [
        r#"{"command": "add_step", "built_in": "remove_crumbs"}"#,
        r#"{"command": "move_step", "step": 2, "to": 1}"#,
        r#"{"command": "set_value", "values": [{"step": 2, "name": "distance", "value": 0.05}]}"#,
    ];
    run_all(&mut app, &steps);
    let [min, max] = bounds(&mut app);
    for axis in 0..3 {
        assert!((max[axis] - 0.45).abs() < 0.01, "{max:?}");
        assert!((min[axis] + 0.45).abs() < 0.01, "{min:?}");
    }
}

/// The values of a built-in step can be set, shown and undone in the same way as those of a
/// script.
#[tag(remove_crumbs)]
#[test]
fn larger_pieces_are_removed_at_a_higher_percentage() {
    let two = "min(box(p, vec3<f32>(0.4)), length(p - vec3<f32>(0.7, 0.0, 0.0)) - 0.2)";
    let mut app = with_step(two, "offset", &[("distance", 0.0)]);
    let add = r#"{"command": "add_step", "built_in": "remove_crumbs"}"#;
    let set =
        r#"{"command": "set_value", "values": [{"step": 2, "name": "percent", "value": 20}]}"#;
    run_all(&mut app, &[add]);
    assert!(app.shows("percent"));
    let both = volume(&mut app);
    run_all(&mut app, &[set]);
    let one = volume(&mut app);
    assert!(
        (one - 0.512).abs() < 0.01 && both > one + 0.02,
        "{both}, {one}"
    );
    run_all(&mut app, &[r#"{"command": "undo"}"#]);
    let again = volume(&mut app);
    assert!((again - both).abs() < 1e-3, "{both}, {again}");
}

/// One half continues past the mirror plane. If its distances are corrected after mirroring,
/// hollowing gives a single cavity, without a wall across the middle.
#[tag(ready_made, true_distances, slow)]
#[test]
fn a_mirrored_half_hollows_as_a_whole() {
    let half = "box(p - vec3<f32>(0.25, 0.0, 0.0), vec3<f32>(0.35, 0.4, 0.4))";
    let mut app = with_step(half, "mirror", &[("x", 0.0)]);
    let steps = [
        r#"{"command": "add_step", "built_in": "true_distances"}"#,
        r#"{"command": "add_step", "ready_made": "hollow"}"#,
        r#"{"command": "set_value", "values": [{"step": 3, "name": "thickness", "value": 0.1}]}"#,
    ];
    run_all(&mut app, &steps);
    let walls = 1.2 * 0.8 * 0.8 - 1.0 * 0.6 * 0.6;
    let volume = volume(&mut app);
    assert!(
        (volume - walls).abs() < 0.03 * walls,
        "{volume} is not {walls}"
    );
}

/// The initial values of a ready-made step depend on the current result. It does not matter
/// which step is previewed, or how soon after a change the step is added.
#[tag(ready_made, slow)]
#[test]
fn a_ready_made_step_starts_from_the_result_as_it_stands() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    volume(&mut app);
    let run = |app: &mut TestApp, command| command::run(app.app.world_mut(), command);
    let add = |script: Option<&str>, ready_made: Option<&str>| Command::AddStep {
        name: None,
        script: script.map(str::to_string),
        built_in: None,
        ready_made: ready_made.map(str::to_string),
    };

    // This replaces a ball that is 1 across with one that is 4 across. The preview still shows
    // the smaller one.
    let larger = "import distill::sdf::sphere;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return sphere(p, 2.0); }";
    run(&mut app, add(Some(larger), None)).unwrap();
    run(&mut app, Command::Preview { step: Some(0) }).unwrap();
    // Even right after the change, the old size must not be used.
    let hollow = add(None, Some("hollow"));
    assert!(run(&mut app, hollow.clone()).unwrap_err().is_not_ready());
    app.run_until(|app| run(app, hollow.clone()).is_ok());
    app.settle();
    assert!(
        app.script().contains("thickness: f32 = 0.08;"),
        "{}",
        app.script()
    );

    // The size from before an undo or a new value must not be used either.
    volume(&mut app);
    run(&mut app, Command::Undo).unwrap();
    run(&mut app, Command::Undo).unwrap();
    assert!(run(&mut app, hollow.clone()).unwrap_err().is_not_ready());
    app.run_until(|app| run(app, hollow.clone()).is_ok());
    app.settle();
    assert!(
        app.script().contains("thickness: f32 = 0.02;"),
        "{}",
        app.script()
    );
}

/// Adds each shape on its own, at its initial size in a box that is 2 across, and compares its
/// volume with one computed by hand.
#[tag(ready_made)]
#[test]
fn shapes_start_at_the_volumes_their_values_say() {
    use std::f32::consts::PI;

    let ball = |r: f32| 4.0 / 3.0 * PI * r.powi(3);
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    for (title, expected) in [
        ("Ball", ball(0.4)),
        ("Box", 0.6 * 0.6 * 0.6),
        ("Cylinder", PI * 0.3 * 0.3 * 0.8),
        ("Cone", PI * 0.4 * 0.4 * 0.8 / 3.0),
        ("Capsule", PI * 0.2 * 0.2 * 0.6 + ball(0.2)),
        ("Torus", 2.0 * PI * PI * 0.4 * 0.1 * 0.1),
        ("Tube", PI * (0.4 * 0.4 - 0.3 * 0.3) * 0.6),
        ("Prism", 3.0 * 0.4 * 0.4 * (PI / 3.0).sin() * 0.6),
        ("Wedge", 0.6 * 0.4 * 0.8 / 2.0),
    ] {
        add_ready_made(&mut app, title);
        let volume = volume(&mut app);
        let off = (volume - expected).abs() / expected;
        assert!(off < 0.01, "{title}: {volume} is not {expected}");
        app.press(egui::Key::Z, CTRL);
    }
}

/// Whatever a shape is combined with, the volumes of its union, subtraction and intersection
/// must add up.
#[tag(ready_made)]
#[test]
fn a_shape_is_a_union_subtraction_or_intersection() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    let ball = volume(&mut app);
    // This is on top of the ball, and 0.3 across.
    add_ready_made(&mut app, "Box");
    let mut with = |operation: f64| {
        let set = Command::SetValue {
            values: vec![distill_protocol::NewValue {
                step: Some(1),
                module: None,
                name: "operation".to_string(),
                value: Some(operation),
                unit: None,
            }],
        };
        command::run(app.app.world_mut(), set).unwrap();
        volume(&mut app)
    };
    let (union, subtraction, intersection) = (with(0.0), with(1.0), with(2.0));
    let shape = 0.3_f32.powi(3);
    let near = |a: f32, b: f32| (a - b).abs() < 0.01 * shape;
    assert!(
        intersection > 0.2 * shape && intersection < 0.8 * shape,
        "{intersection}"
    );
    assert!(near(union, ball + shape - intersection), "{union}");
    assert!(near(subtraction, ball - intersection), "{subtraction}");
}
