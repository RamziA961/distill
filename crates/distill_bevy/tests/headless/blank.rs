//! Tests objects without a mesh, whose field is empty until steps add shapes to it.

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
    tasks::block_on,
};
use distill_bevy::{
    FieldAt, FieldSource, GridRoom, MeshBand, PipelineStatus, PipelineStep, SdfData, SdfPipeline,
    VoxelizeTargetMarker, VoxelizedSdf,
};
use distill_core::{SparseField, WorkBox, object::Operation};
use distill_gpu::ReadbackError;

use super::{
    add_pipeline, add_script, edit_pipeline, headless_app, matches_distance, read_back, set_values,
    step_with, try_read_sparse_at, update, update_until,
};
use test_tag::tag;

/// Adds a sphere of radius `r` with its centre at `(x, 0, 0)`.
const SPHERE: &str = "
    import distill::sdf::{op_union, sphere};
    override x: f32 = 0.0;
    override r: f32 = 0.5;
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        return op_union(d, sphere(p - vec3<f32>(x, 0.0, 0.0), r));
    }
";

/// A blank object in a box 2 wide, which runs `steps`. Returns once it has settled.
fn blank(app: &mut App, steps: Vec<PipelineStep>) -> Entity {
    let pipeline = add_pipeline(app, steps);
    let blank = app
        .world_mut()
        .spawn((
            VoxelizeTargetMarker,
            FieldSource::Blank(WorkBox::default()),
            SdfPipeline::new(pipeline),
        ))
        .id();
    settle(app, blank);
    blank
}

fn settle(app: &mut App, entity: Entity) {
    update_until(app, "the blank object to settle", |world| {
        world
            .get::<PipelineStatus>(entity)
            .is_some_and(PipelineStatus::is_settled)
    });
}

/// Asserts that no step of `entity` failed and that its result is `expected` at each point.
fn assert_result(world: &World, entity: Entity, expected: impl Fn(Vec3) -> f32) {
    let status = world.get::<PipelineStatus>(entity).unwrap();
    assert!(status.error().is_none() && status.step_error(0).is_none());
    let grid = world.get::<SdfData>(entity).unwrap().grid;
    for (index, value) in grid.indices().zip(read_back(world, entity)) {
        let p = grid.voxel_center(index);
        let expected = expected(p);
        assert!(
            matches_distance(&grid, value, expected),
            "{value} at {p}, expected {expected}"
        );
    }
}

/// Asserts that `entity`'s result has no surface.
fn assert_nothing(world: &World, entity: Entity) {
    let lowest = read_back(world, entity)
        .into_iter()
        .fold(f32::INFINITY, f32::min);
    assert!(lowest > 1.0, "{lowest}");
}

#[test]
fn a_shape_added_to_nothing_is_that_shape() {
    let mut app = headless_app();
    let sphere = add_script(&mut app, SPHERE);
    let entity = blank(&mut app, vec![PipelineStep::new(sphere)]);
    assert_result(app.world(), entity, |p| p.length() - 0.5);
}

/// Two shapes are blended and then hollowed. Each step reads what the one before it left.
#[test]
fn shapes_blend_and_hollow_as_worked_out_directly() {
    let mut app = headless_app();
    let sphere = add_script(&mut app, SPHERE);
    let blend = add_script(
        &mut app,
        "import distill::sdf::{op_smooth_union, sphere};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return op_smooth_union(d, sphere(p - vec3<f32>(0.4, 0.0, 0.0), 0.4), 0.2);
         }",
    );
    let hollow = add_script(
        &mut app,
        "import distill::sdf::shell;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return shell(d, 0.1); }",
    );
    let steps = [sphere, blend, hollow].map(PipelineStep::new);
    let entity = blank(&mut app, steps.into());
    assert_result(app.world(), entity, |p| {
        let (a, b) = (p.length() - 0.5, (p - Vec3::X * 0.4).length() - 0.4);
        let h = (0.5 + 0.5 * (b - a) / 0.2).clamp(0.0, 1.0);
        let blended = b + (a - b) * h - 0.2 * h * (1.0 - h);
        blended.max(-blended - 0.1)
    });
}

/// The distances of this shape are half of what they should be, so hollowing it gives a wall
/// twice as thick. Once the distances are measured again, the wall is as thick as asked for.
#[tag(true_distances)]
#[test]
fn a_wall_is_the_thickness_asked_for_after_measuring_distances_again() {
    let mut app = headless_app();
    let shallow = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return 0.5 * (length(p) - 0.7); }",
    );
    let hollow = add_script(
        &mut app,
        "import distill::sdf::shell;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return shell(d, 0.1); }",
    );
    let steps = vec![
        PipelineStep::new(shallow),
        PipelineStep::built_in(Operation::TrueDistances),
        PipelineStep::new(hollow),
    ];
    let entity = blank(&mut app, steps);
    let wall = |ball: f32, thickness: f32| ball.max(-ball - thickness);
    assert_result(app.world(), entity, |p| wall(p.length() - 0.7, 0.1));

    // When the step is switched off, the distances stay as they were.
    let pipeline = app.world().get::<SdfPipeline>(entity).unwrap();
    let pipeline = pipeline.pipeline.clone();
    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = false);
    settle(&mut app, entity);
    assert_result(app.world(), entity, |p| wall(0.5 * (p.length() - 0.7), 0.1));
}

/// If a shape is grown after its distances have been measured again, it keeps everything that it
/// grew by, however wrong the distances were before. The grid makes room for the right size, and
/// not for what the wrong distances would give.
#[tag(true_distances)]
#[test]
fn a_shape_grown_after_measuring_distances_again_is_whole() {
    for steepness in [0.05, 0.5, 4.0] {
        let mut app = headless_app();
        let ball = add_script(
            &mut app,
            &format!(
                "fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {steepness:?} * (length(p) - 0.9); }}"
            ),
        );
        let grow = add_script(
            &mut app,
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.3; }",
        );
        let steps = vec![
            PipelineStep::new(ball),
            PipelineStep::built_in(Operation::TrueDistances),
            PipelineStep::new(grow),
        ];
        let entity = blank(&mut app, steps);
        let grid = app.world().get::<SdfData>(entity).unwrap().grid;
        let reach = grid
            .voxel_center(grid.resolution - 1)
            .min(-grid.min)
            .min_element();
        assert!(reach > 1.2, "{steepness}: the grid reaches {reach}");
        assert_result(app.world(), entity, |p| p.length() - 1.2);
    }
}

/// A shape is measured again and hollowed, and then trimmed to a smaller size. It keeps its
/// wall, although the surface outside that wall was trimmed away. The grid contains the shape as
/// it was measured, and not only what is left of it.
#[tag(true_distances)]
#[test]
fn a_shape_trimmed_after_measuring_distances_again_keeps_its_wall() {
    let mut app = headless_app();
    let [ball, hollow, trim] = [
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 1.1; }",
        "import distill::sdf::shell;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return shell(d, 0.2); }",
        "import distill::sdf::box;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, box(p, vec3<f32>(0.95))); }",
    ]
    .map(|script| PipelineStep::new(add_script(&mut app, script)));
    let measure = PipelineStep::built_in(Operation::TrueDistances);
    let entity = blank(&mut app, vec![ball, measure, hollow, trim]);
    let grid = app.world().get::<SdfData>(entity).unwrap().grid;
    let values = read_back(app.world(), entity);
    // Along z, the wall goes from 0.9 to where the box trims it.
    for (z, solid) in [(0.85, false), (0.925, true), (0.97, false)] {
        let voxel = ((Vec3::new(0.0, 0.0, z) - grid.min) / grid.voxel_size).as_uvec3();
        let value = values[grid.linear_index(voxel)];
        assert_eq!(value < 0.0, solid, "{value} at {z}");
    }
}

/// A rod outside the final grid is too thin for the corners of the first rough look. Its
/// distances are measured again and it is grown, so that it reaches back into the grid, while
/// the rest of it is trimmed away. The closer look finds it.
#[tag(true_distances)]
#[test]
fn a_thin_part_trimmed_after_measuring_distances_again_is_not_lost() {
    let mut app = headless_app();
    let [shape, grow, trim] = [
        "import distill::sdf::{capsule, op_union, sphere};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let end = vec3<f32>(0.3, 1.156, 0.031);
             let rod = capsule(p, end * vec3<f32>(-1.0, 1.0, 1.0), end, 0.02);
             return op_union(sphere(p, 0.5), rod);
         }",
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.3; }",
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, p.y - 0.95); }",
    ]
    .map(|script| PipelineStep::new(add_script(&mut app, script)));
    let measure = PipelineStep::built_in(Operation::TrueDistances);
    let entity = blank(&mut app, vec![shape, measure, grow, trim]);
    let grid = app.world().get::<SdfData>(entity).unwrap().grid;
    let values = read_back(app.world(), entity);
    // The ball reaches up to 0.8, and the rod comes down to 0.836.
    for (y, solid) in [(0.75, true), (0.9, true), (0.97, false)] {
        let voxel = ((Vec3::new(0.0, y, 0.031) - grid.min) / grid.voxel_size).as_uvec3();
        let value = values[grid.linear_index(voxel)];
        assert_eq!(value < 0.0, solid, "{value} at {y}");
    }
}

/// A run can run out of bricks, for example when a step that needs many is switched on. It is
/// then not shown, because parts of the model are missing from it.
#[tag(budget)]
#[test]
fn a_run_without_room_for_its_bricks_is_not_shown() {
    let mut app = headless_app();
    let [shape, slats] = [
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 0.4; }",
        "import distill::sdf::box;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let slats = abs(fract(p.x * 12.0) - 0.5) / 12.0 - 0.02;
             return max(box(p, vec3<f32>(0.95)), slats);
         }",
    ]
    .map(|script| PipelineStep::new(add_script(&mut app, script)));
    let measure = PipelineStep::built_in(Operation::TrueDistances);
    let off = PipelineStep {
        enabled: false,
        ..slats
    };
    let entity = blank(&mut app, vec![shape, off, measure]);
    let pipeline = (app.world().get::<SdfPipeline>(entity).unwrap())
        .pipeline
        .clone();
    let first = read_shown(app.world(), entity).unwrap().brick_count();
    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = true);
    // The status still says settled until the edit has been noticed.
    update(&mut app);
    update_until(&mut app, "the steps to settle", |world| {
        let shown = read_shown(world, entity);
        assert!(
            !matches!(shown, Err(ReadbackError::NotWhole)),
            "shown with parts missing"
        );
        world.get::<PipelineStatus>(entity).unwrap().is_settled()
    });
    let last = read_shown(app.world(), entity).unwrap().brick_count();
    assert!(last > 5 * first, "{first} bricks, then only {last}");
}

/// The result that `entity` shows, copied back to the CPU.
fn read_shown(world: &World, entity: Entity) -> std::result::Result<SparseField, ReadbackError> {
    let sdf = world.get::<SdfData>(entity).unwrap();
    let (device, queue) = (
        world.resource::<RenderDevice>(),
        world.resource::<RenderQueue>(),
    );
    sdf.read_back(device, queue).expect("a run has been shown")
}

/// Growing, hollowing or cutting nothing leaves nothing, and so does having no steps at all.
#[test]
fn nothing_stays_nothing_until_a_shape_is_added() {
    let mut app = headless_app();
    let entity = blank(&mut app, Vec::new());
    assert_nothing(app.world(), entity);

    let pipeline = app
        .world()
        .get::<SdfPipeline>(entity)
        .unwrap()
        .pipeline
        .clone();
    for expression in [
        "d - 0.3",
        "shell(d, 0.2)",
        "op_difference(d, sphere(p, 0.5))",
        "op_intersection(d, sphere(p, 0.5))",
        "sample_sdf(p + 0.1)",
    ] {
        let script = add_script(
            &mut app,
            &format!(
                "import distill::sdf::{{op_difference, op_intersection, shell, sphere}};
                 import distill::script::sample_sdf;
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {expression}; }}"
            ),
        );
        edit_pipeline(&mut app, &pipeline, |p| {
            p.steps = vec![PipelineStep::new(script)];
        });
        app.update();
        settle(&mut app, entity);
        assert_nothing(app.world(), entity);
    }
}

/// A blank field is exact everywhere. A step whose surface moves with it therefore does not need
/// it to hold more, as it would with a mesh this far from its surface.
#[tag(readback)]
#[test]
fn reading_nothing_asks_for_no_more_of_it() {
    let mut app = headless_app();
    // The distance is 20 everywhere, so this makes a sphere of radius 0.5.
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 0.5 + (d - 20.0); }",
    );
    let entity = blank(&mut app, vec![PipelineStep::new(script)]);
    assert_result(app.world(), entity, |p| p.length() - 0.5);
    let band = app.world().get::<VoxelizedSdf>(entity).unwrap().band();
    assert_eq!(band, MeshBand::default());
    let wanted = app.world().get::<MeshBand>(entity).copied();
    assert_eq!(wanted.unwrap_or_default(), MeshBand::default());
}

/// The box only says at what size to work, and does not limit anything. A shape that reaches
/// past it is still whole, with voxels just as fine.
#[test]
fn a_shape_past_the_box_is_whole() {
    let mut app = headless_app();
    let step = step_with(&mut app, SPHERE, &[("x", 0.0)]);
    let entity = blank(&mut app, vec![step]);
    let voxel = app.world().get::<SdfData>(entity).unwrap().grid.voxel_size;

    let pipeline = app
        .world()
        .get::<SdfPipeline>(entity)
        .unwrap()
        .pipeline
        .clone();
    let step = step_with(&mut app, SPHERE, &[("x", 1.2)]);
    edit_pipeline(&mut app, &pipeline, |p| p.steps.push(step));
    app.update();
    settle(&mut app, entity);
    let grid = app.world().get::<SdfData>(entity).unwrap().grid;
    assert!(grid.bounds().max.x > 1.7, "{:?}", grid.bounds());
    assert_eq!(grid.voxel_size, voxel);
    assert_result(app.world(), entity, |p| {
        p.length().min((p - Vec3::X * 1.2).length()) - 0.5
    });
    let room = app.world().get::<GridRoom>(entity).unwrap();
    assert!(room.is_settled());
}

/// Averages the model at many points, too many for an exact mesh to run the steps before for each.
const BLUR: &str = "
    import distill::script::blur;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 0.05); }
";

/// An exact mesh is of the model as it was when it was asked for. It can start from the output of a
/// step in the middle, which the preview may show at the time. Later runs write over that one.
#[tag(readback)]
#[test]
fn an_exact_mesh_is_not_changed_by_later_runs() {
    let mut app = headless_app();
    let steps = vec![
        step_with(&mut app, SPHERE, &[]),
        PipelineStep::new(add_script(&mut app, BLUR)),
    ];
    let blank = blank(&mut app, steps);
    let pipeline = {
        let mut piped = app.world_mut().get_mut::<SdfPipeline>(blank).unwrap();
        piped.preview = Some(0);
        piped.pipeline.clone()
    };
    update_until(&mut app, "the first step to be previewed", |world| {
        let sdf = world.get::<SdfData>(blank).unwrap();
        sdf.preview != sdf.sdf
    });
    // Changes the ball's size on every frame, down from `from`. The pipeline does not settle in the
    // meantime, so its runs take turns with the same few fields.
    let drag = |app: &mut App, from: f64| {
        for change in 0..20 {
            let r = from - 0.005 * f64::from(change);
            set_values(app, &pipeline, 0, &[("r", r)]);
            update(app);
        }
    };
    // The first runs still change how much room the fields have, and make new ones for that.
    drag(&mut app, 0.6);
    settle(&mut app, blank);

    let world = app.world();
    let field = try_read_sparse_at(world, blank, FieldAt::Result).unwrap();
    let mesher = world.get::<SdfData>(blank).unwrap().exact_mesher(
        world.get::<FieldSource>(blank).unwrap(),
        world.resource::<RenderDevice>(),
        world.resource::<RenderQueue>(),
    );
    let mesher = mesher.unwrap();
    let before = block_on(mesher.mesh(&field)).unwrap();
    drag(&mut app, 0.49);
    let after = block_on(mesher.mesh(&field)).unwrap();
    assert!(before.positions == after.positions, "the mesh has changed");
}
