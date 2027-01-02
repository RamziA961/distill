//! What an export would write, drawn in place of the field, with everything that is wrong with it
//! marked. It shows what someone gets before they export it. There is a mode for the mesh, which may
//! need a repair, and one for the solid that CAD programs need, which a model cannot always become.
//!
//! Either is made by the same code as an export, in the background, and made again whenever the
//! result changes in its mode.

use std::ops::ControlFlow;

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_bevy::{FieldId, Pipeline, PipelineStatus, PreviewSystems, SdfData, SdfPipeline};
use distill_core::{MeshCheck, SdfGrid, TriangleMesh, parallel};
use distill_solid::FaceMap;

use crate::{
    error::UserError,
    measure::Totals,
    object::{refuse_broken, settled},
    output::{Background, Examined},
    view::{
        camera::{CameraControls, turn::Turn},
        mode::{Mode, OFFERS_SOLID, ShownIn},
        triangles::usual_edge,
    },
};
use drawing::{Drawing, Lines, MarkerMaterial, Marks};
pub use faces::SolidFaces;
pub use problems::Kind;
use problems::{Problem, in_mesh, in_solid};

mod drawing;
mod faces;
mod problems;
mod stand_in;

/// Makes and draws the exported mesh and the solid in their modes.
pub struct ExportedViewPlugin;

impl Plugin for ExportedViewPlugin {
    fn build(&self, app: &mut App) {
        let changed = resource_changed::<ExportedView>.or_eager(resource_changed::<ExportedTools>);
        app.init_resource::<ExportedView>()
            .init_resource::<ExportedTools>()
            .add_plugins(drawing::plugin)
            .add_systems(
                Update,
                (
                    notice_change,
                    put_tools_away.run_if(resource_changed::<Mode>),
                    make.run_if(resource_exists::<RenderDevice>.and_then(has_work)),
                    stand_in::update.after(PreviewSystems),
                    (
                        look_at_picked.before(CameraControls),
                        highlight_picked,
                        show_marks,
                    )
                        .run_if(changed),
                )
                    .chain(),
            );
        // The condition lets the compiler leave these out of a build without the mode for the solid.
        if OFFERS_SOLID {
            // Something that was just made only has its place in the view after that frame, so these come
            // before `make`.
            let choose = (faces::choose, faces::highlight).chain();
            app.add_systems(Update, choose.after(put_tools_away).before(make));
        }
    }
}

/// The exported mesh or the solid, and how far making it has got.
#[derive(Resource, Default)]
pub struct ExportedView {
    what: What,
    stage: Stage,
}

/// What an export could write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Mesh { sharp_edges: bool },
    Solid,
}

impl Default for What {
    fn default() -> Self {
        Self::Mesh { sharp_edges: false }
    }
}

impl What {
    /// The mode that shows it.
    fn mode(self) -> Mode {
        match self {
            Self::Mesh { .. } => Mode::Mesh,
            Self::Solid => Mode::Solid,
        }
    }
}

#[derive(Default)]
enum Stage {
    /// It is not there, or is out of date.
    #[default]
    Wanted,
    Making(Background<Result<Made, UserError>>),
    Shown(Found),
    Failed(UserError),
}

/// What has been made, but is not drawn yet.
struct Made {
    drawing: Drawing,
    /// Those that the user can point at, if it is a solid.
    faces: Option<SolidFaces>,
    found: Found,
}

/// What is known about the mesh or the solid.
pub struct Found {
    pub made_of: MadeOf,
    /// The size and volume of the mesh itself. A solid is found on a mesh, and has nearly the same.
    pub totals: Totals,
    /// The largest of each kind comes first.
    problems: Vec<(Kind, Vec<Problem>)>,
}

/// What something that was made consists of, and how many of these there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeOf {
    Triangles(usize),
    Faces(usize),
}

impl Found {
    /// The kinds of problems that were looked for in a mesh, or those that are in the way of a solid,
    /// and how many there are of each.
    pub fn problems(&self) -> impl Iterator<Item = (Kind, usize)> {
        (self.problems.iter()).map(|(kind, problems)| (*kind, problems.len()))
    }

    fn problem(&self, Picked { kind, index }: Picked) -> Option<&Problem> {
        let (_, problems) = self.problems.iter().find(|(other, _)| *other == kind)?;
        problems.get(index)
    }
}

/// How far the exported mesh or the solid has got.
pub enum Progress<'a> {
    Making,
    Failed(&'a UserError),
    Done(&'a Found),
}

impl ExportedView {
    /// How far it has got, with what is known about it once it is there.
    pub fn progress(&self) -> Progress<'_> {
        match &self.stage {
            Stage::Wanted | Stage::Making(_) => Progress::Making,
            Stage::Failed(error) => Progress::Failed(error),
            Stage::Shown(found) => Progress::Done(found),
        }
    }
}

/// What the user has chosen to see of the exported mesh or the solid.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct ExportedTools {
    /// Whether the mesh is made with sharp edges.
    pub sharp_edges: bool,
    /// The tool that marks what is wrong, if it is on.
    pub problems: Option<Marking>,
}

/// Which problems are marked. At first, none are in a mesh, and all are in a solid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marking {
    /// The kinds for which the user has chosen otherwise.
    changed: Vec<Kind>,
    picked: Option<Picked>,
    /// How often the user has asked to look at a problem. This tells apart two requests for the same
    /// one, between which the user may have looked elsewhere.
    looks: u32,
}

/// A problem, by its kind and its position among those of the same kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picked {
    pub kind: Kind,
    pub index: usize,
}

impl Marking {
    /// Whether the problems of this kind are marked.
    pub fn has(&self, kind: Kind) -> bool {
        self.changed.contains(&kind) != kind.is_marked_at_first()
    }

    /// Marks the problems of this kind, or no longer if they are marked.
    pub fn toggle(&mut self, kind: Kind) {
        match self.changed.iter().position(|&changed| changed == kind) {
            Some(at) => _ = self.changed.swap_remove(at),
            None => self.changed.push(kind),
        }
        if !self.has(kind) {
            self.picked.take_if(|picked| picked.kind == kind);
        }
    }

    /// The problem that was last looked at.
    pub fn picked(&self) -> Option<Picked> {
        self.picked
    }

    /// Looks at one of the `count` problems of this kind: the next one if `forward` is set, or else
    /// the one before. The first one is the largest.
    pub fn look_at_next(&mut self, kind: Kind, count: usize, forward: bool) {
        if count == 0 {
            return;
        }
        let last = self.picked.filter(|picked| picked.kind == kind);
        let index = match (last, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(last), true) => (last.index + 1) % count,
            (Some(last), false) => (last.index + count - 1) % count,
        };
        self.picked = Some(Picked { kind, index });
        self.looks += 1;
    }
}

impl ExportedTools {
    fn picked(&self) -> Option<Picked> {
        self.problems.as_ref()?.picked
    }
}

/// The entity that has everything that draws the mesh or the solid below it. This is a child of the
/// model's entity, which is not drawn itself.
#[derive(Component)]
struct Drawn;

/// What is marked in one mode means nothing in the next, and a mode starts afresh when it is entered
/// again. The tool that marks is on from the start for a solid.
fn put_tools_away(mode: Res<Mode>, mut tools: ResMut<ExportedTools>) {
    tools.problems = (*mode == Mode::Solid).then(Marking::default);
}

/// What the mesh or the solid is made from. If any of this changes, it has to be made again.
#[derive(PartialEq)]
struct MadeFrom {
    model: Entity,
    field: FieldId,
    grid: SdfGrid,
    /// Why nothing can be made, if a step is broken. The field stays the same then, but this names the
    /// step.
    refused: Option<UserError>,
}

/// Drops what was made, or the work on it, once it should be made of another result or in another
/// way.
fn notice_change(
    mode: Res<Mode>,
    mut view: ResMut<ExportedView>,
    mut tools: ResMut<ExportedTools>,
    results: Query<(Entity, &SdfData, &SdfPipeline, &PipelineStatus)>,
    pipelines: Res<Assets<Pipeline>>,
    mut last: Local<Option<MadeFrom>>,
) {
    // `SdfData` also changes with the preview, which an export does not read. A run never writes to
    // the field that is the result, so a new result is always another field.
    let results = results.iter().next();
    let result = results.map(|(model, sdf, pipeline, status)| MadeFrom {
        model,
        field: sdf.sdf.id(),
        grid: sdf.grid,
        refused: (pipelines.get(&pipeline.pipeline))
            .and_then(|pipeline| refuse_broken(status, &pipeline.steps).err()),
    });
    let what = match *mode {
        Mode::Mesh => What::Mesh {
            sharp_edges: tools.sharp_edges,
        },
        Mode::Solid => What::Solid,
        // What is there can still be wanted again.
        Mode::Field | Mode::Source => view.what,
    };
    if *last == result && view.what == what {
        return;
    }
    *last = result;
    view.what = what;
    view.stage = Stage::Wanted;
    if let Some(marking) = &mut tools.problems {
        marking.picked = None;
    }
}

/// Whether [`make`] has anything to do.
fn has_work(mode: Res<Mode>, view: Res<ExportedView>, drawn: Query<(), With<Drawn>>) -> bool {
    match view.stage {
        Stage::Wanted => *mode == view.what.mode() || !drawn.is_empty(),
        Stage::Making(_) => true,
        Stage::Shown(_) | Stage::Failed(_) => false,
    }
}

/// Makes the mesh or the solid in its mode, and draws it once it is there. Leaving the mode cancels
/// this.
fn make(world: &mut World) {
    let mode = *world.resource::<Mode>();
    let mut view = world.resource_mut::<ExportedView>();
    let what = view.what;
    let in_mode = mode == what.mode();
    let stage = match std::mem::take(&mut view.stage) {
        Stage::Wanted => {
            clear(world);
            match in_mode && settled(world) {
                true => match start(world, what) {
                    Ok(making) => Stage::Making(making),
                    Err(error) => fail(world, error, mode),
                },
                false => Stage::Wanted,
            }
        }
        Stage::Making(_) if !in_mode => Stage::Wanted,
        Stage::Making(making) => match making.advance(world.resource::<RenderDevice>()) {
            ControlFlow::Continue(making) => Stage::Making(making),
            ControlFlow::Break(Ok(made)) => {
                draw(world, made.drawing, made.faces, mode);
                Stage::Shown(made.found)
            }
            ControlFlow::Break(Err(error)) => fail(world, error, mode),
        },
        stage => stage,
    };
    world.resource_mut::<ExportedView>().stage = stage;
}

fn start(world: &mut World, what: What) -> Result<Background<Result<Made, UserError>>, UserError> {
    match what {
        What::Mesh { sharp_edges } => Background::mesh(world, sharp_edges, Made::of_mesh),
        // The condition lets the compiler leave all code for the solid out of a build without its mode.
        What::Solid if OFFERS_SOLID => Background::solid(world, Made::of_solid),
        What::Solid => Err(UserError::new("This build of distill cannot make solids.")),
    }
}

impl Made {
    async fn of_mesh(mesh: TriangleMesh) -> Self {
        let check = MeshCheck::of(&mesh).await;
        let totals = Totals::of_mesh(&mesh);
        parallel::pause().await;
        let found = Found {
            made_of: MadeOf::Triangles(mesh.triangles.len()),
            totals,
            problems: in_mesh::find(&mesh, &check),
        };
        parallel::pause().await;
        let lines = Lines::Triangles {
            edge_length: usual_edge(mesh.iter_triangles()),
        };
        Self {
            drawing: Drawing::new(&mesh, &found.problems, lines),
            faces: None,
            found,
        }
    }

    async fn of_solid(examined: Examined) -> Self {
        let totals = Totals::of_mesh(&examined.mesh);
        parallel::pause().await;
        let found = Found {
            made_of: MadeOf::Faces(examined.faces.faces.len()),
            totals,
            problems: in_solid::find(&examined).await,
        };
        parallel::pause().await;
        let FaceMap {
            faces,
            of_triangles,
            edges,
        } = examined.faces;
        Self {
            drawing: Drawing::new(&examined.mesh, &found.problems, Lines::Outline(edges)),
            faces: Some(SolidFaces::new(&examined.mesh, faces, of_triangles).await),
            found,
        }
    }
}

/// Removes what was made from the view.
fn clear(world: &mut World) {
    let mut drawn = world.query_filtered::<Entity, With<Drawn>>();
    for entity in drawn.iter(world).collect::<Vec<_>>() {
        world.despawn(entity);
    }
}

/// Draws what was made, which is then shown in this `mode`.
fn draw(world: &mut World, drawing: Drawing, faces: Option<SolidFaces>, mode: Mode) {
    if let Some(parent) = add_drawn(world, mode) {
        drawing.spawn(world, parent);
        if let Some(faces) = faces {
            world.entity_mut(parent).insert(faces);
        }
    }
}

/// Leaves the view empty in this `mode`, because there is nothing to show. The field in its place
/// could be taken for what an export writes.
fn fail(world: &mut World, error: UserError, mode: Mode) -> Stage {
    add_drawn(world, mode);
    Stage::Failed(error)
}

/// Adds the entity for what is shown in this `mode`, with nothing in it yet.
fn add_drawn(world: &mut World, mode: Mode) -> Option<Entity> {
    let mut models = world.query_filtered::<Entity, With<SdfPipeline>>();
    let model = models.iter(world).next()?;
    let drawn = (Drawn, ShownIn(mode), Transform::default());
    Some(world.spawn((drawn, ChildOf(model))).id())
}

/// Moves the camera to the picked problem each time the user asks, to look at it from outside.
fn look_at_picked(
    view: Res<ExportedView>,
    tools: Res<ExportedTools>,
    mut last: Local<u32>,
    drawn: Query<&GlobalTransform, With<Drawn>>,
    mut turns: MessageWriter<Turn>,
) {
    let looks = tools.problems.as_ref().map_or(0, |marking| marking.looks);
    if std::mem::replace(&mut *last, looks) == looks {
        return;
    }
    let (Stage::Shown(found), Some(picked)) = (&view.stage, tools.picked()) else {
        return;
    };
    let (Some(problem), Some(drawn)) = (found.problem(picked), drawn.iter().next()) else {
        return;
    };
    turns.write(Turn::LookAt {
        target: drawn.transform_point(problem.center),
        distance: problem.from * drawn.scale().x,
        from: (problem.outward != Vec3::ZERO).then_some(problem.outward),
    });
}

/// Makes the ring of the problem that was picked stand out.
fn highlight_picked(
    tools: Res<ExportedTools>,
    marks: Query<(&Marks, &Children)>,
    rings: Query<&MeshMaterial3d<MarkerMaterial>>,
    mut materials: ResMut<Assets<MarkerMaterial>>,
) {
    for (Marks(kind), parts) in &marks {
        let picked = tools.picked().filter(|picked| picked.kind == *kind);
        let picked = picked.map_or(-1, |picked| picked.index as i32);
        for MeshMaterial3d(ring) in rings.iter_many(parts).flatten() {
            if let Some(mut ring) = materials.get_mut(ring)
                && ring.picked != picked
            {
                ring.picked = picked;
            }
        }
    }
}

/// Draws the marks of the kinds that the user has asked to see.
fn show_marks(tools: Res<ExportedTools>, mut marks: Query<(&Marks, &mut Visibility)>) {
    for (Marks(kind), mut visibility) in &mut marks {
        let marking = tools.problems.as_ref();
        visibility.set_if_neq(match marking.is_some_and(|marking| marking.has(*kind)) {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
}
