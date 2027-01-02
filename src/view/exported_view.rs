//! What an export would write, drawn in place of the field, with everything that is wrong with it
//! marked. It shows what someone gets before they export it. There is a mode for the mesh, which may
//! need a repair, and one for the solid that CAD programs need, which a model cannot always become.
//!
//! Either is made by the same code as an export, in the background, and made again whenever the
//! result changes in its mode.

use std::ops::ControlFlow;

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_bevy::{FieldId, SdfData, SdfPipeline};
use distill_core::{MeshCheck, SdfGrid, TriangleMesh, parallel};

use crate::{
    error::UserError,
    measure::Totals,
    object::settled,
    output::{Background, Examined},
    view::{
        camera::{CameraControls, MainCamera, orbit::OrbitCamera, turn::Turn},
        mode::{Mode, ShownIn},
    },
};
use drawing::{Drawing, MarkerMaterial, Marks};
pub use problems::Kind;
use problems::{Problem, in_mesh, in_solid};

mod drawing;
mod problems;

/// Makes and draws the exported mesh and the solid in their modes.
pub struct ExportedViewPlugin;

impl Plugin for ExportedViewPlugin {
    fn build(&self, app: &mut App) {
        let changed = resource_changed::<ExportedView>.or_eager(resource_changed::<MeshTools>);
        app.init_resource::<ExportedView>()
            .init_resource::<MeshTools>()
            .add_plugins(drawing::plugin)
            .add_systems(
                Update,
                (
                    notice_change,
                    put_tools_away.run_if(resource_changed::<Mode>),
                    make.run_if(resource_exists::<RenderDevice>.and_then(has_work)),
                    (
                        look_at_picked.before(CameraControls),
                        highlight_picked,
                        show_marks,
                    )
                        .run_if(changed),
                )
                    .chain(),
            );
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

    /// What is marked before the user chooses. In a solid, that is all that is in its way, because
    /// someone who looks at it wants to know just that.
    fn first_marking(&self) -> Option<Marking> {
        match (&self.what, &self.stage) {
            (What::Solid, Stage::Shown(found)) => {
                Some(Marking::of(found.problems().map(|(kind, _)| kind)))
            }
            _ => None,
        }
    }
}

/// What the user has chosen to see of the exported mesh.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct MeshTools {
    /// Whether the mesh is made with sharp edges.
    pub sharp_edges: bool,
    /// The tool that marks what is wrong, if it is on.
    pub problems: Option<Marking>,
}

/// Which problems the user has asked to see. At first, none are marked in a mesh, and all are in a
/// solid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marking {
    kinds: Vec<Kind>,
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
    /// Marks the problems of all these kinds.
    fn of(kinds: impl Iterator<Item = Kind>) -> Self {
        Self {
            kinds: kinds.collect(),
            ..Self::default()
        }
    }

    /// Whether the problems of this kind are marked.
    pub fn has(&self, kind: Kind) -> bool {
        self.kinds.contains(&kind)
    }

    /// Marks the problems of this kind, or no longer if they are marked.
    pub fn toggle(&mut self, kind: Kind) {
        if self.has(kind) {
            self.kinds.retain(|&other| other != kind);
            self.picked.take_if(|picked| picked.kind == kind);
        } else {
            self.kinds.push(kind);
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

impl MeshTools {
    fn picked(&self) -> Option<Picked> {
        self.problems.as_ref()?.picked
    }
}

/// The entity that has everything that draws the mesh or the solid below it. This is a child of the
/// model's entity, which is not drawn itself.
#[derive(Component)]
struct Drawn;

/// What is marked in one mode means nothing in the next, and a mode starts afresh when it is entered
/// again.
fn put_tools_away(view: Res<ExportedView>, mut tools: ResMut<MeshTools>) {
    let marking = view.first_marking();
    if tools.problems != marking {
        tools.problems = marking;
    }
}

/// Drops what was made, or the work on it, once it should be made of another result or in another
/// way.
fn notice_change(
    mode: Res<Mode>,
    mut view: ResMut<ExportedView>,
    mut tools: ResMut<MeshTools>,
    results: Query<(Entity, &SdfData)>,
    mut last: Local<Option<(Entity, FieldId, SdfGrid)>>,
) {
    // `SdfData` also changes with the preview, which an export does not read. A run never writes to
    // the field that is the result, so a new result is always another field.
    let results = results.iter().next();
    let result = results.map(|(model, sdf)| (model, sdf.sdf.id(), sdf.grid));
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
                    Err(error) => Stage::Failed(error),
                },
                false => Stage::Wanted,
            }
        }
        Stage::Making(_) if !in_mode => Stage::Wanted,
        Stage::Making(making) => match making.advance(world.resource::<RenderDevice>()) {
            ControlFlow::Continue(making) => Stage::Making(making),
            ControlFlow::Break(Ok(made)) => {
                draw(world, made.drawing, mode);
                Stage::Shown(made.found)
            }
            ControlFlow::Break(Err(error)) => Stage::Failed(error),
        },
        stage => stage,
    };
    let is_new = matches!(stage, Stage::Shown(_));
    let mut view = world.resource_mut::<ExportedView>();
    view.stage = stage;
    // This happens once for each solid, as there is nothing left to make after it.
    if is_new && let Some(marking) = view.first_marking() {
        world.resource_mut::<MeshTools>().problems = Some(marking);
    }
}

fn start(world: &mut World, what: What) -> Result<Background<Result<Made, UserError>>, UserError> {
    match what {
        What::Mesh { sharp_edges } => Background::mesh(world, sharp_edges, Made::of_mesh),
        What::Solid => Background::solid(world, Made::of_solid),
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
        Self {
            drawing: Drawing::new(&mesh, &found.problems, true),
            found,
        }
    }

    async fn of_solid(examined: Examined) -> Self {
        let totals = Totals::of_mesh(&examined.mesh);
        parallel::pause().await;
        let found = Found {
            made_of: MadeOf::Faces(examined.faces),
            totals,
            problems: in_solid::find(&examined),
        };
        parallel::pause().await;
        Self {
            drawing: Drawing::new(&examined.mesh, &found.problems, false),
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
fn draw(world: &mut World, drawing: Drawing, mode: Mode) {
    let mut models = world.query_filtered::<Entity, With<SdfPipeline>>();
    let Some(model) = models.iter(world).next() else {
        return;
    };
    let parent = (Drawn, ShownIn(mode), Transform::default());
    let parent = world.spawn((parent, ChildOf(model))).id();
    drawing.spawn(world, parent);
}

/// Moves the camera to the picked problem each time the user asks, to look at it from outside.
fn look_at_picked(
    view: Res<ExportedView>,
    tools: Res<MeshTools>,
    mut last: Local<u32>,
    drawn: Query<&GlobalTransform, With<Drawn>>,
    mut orbit: Single<&mut OrbitCamera, With<MainCamera>>,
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
    orbit.look_closer(
        drawn.transform_point(problem.center),
        problem.from * drawn.scale().x,
    );
    if problem.outward != Vec3::ZERO {
        turns.write(Turn::From(problem.outward));
    }
}

/// Makes the ring of the problem that was picked stand out.
fn highlight_picked(
    tools: Res<MeshTools>,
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
fn show_marks(tools: Res<MeshTools>, mut marks: Query<(&Marks, &mut Visibility)>) {
    for (Marks(kind), mut visibility) in &mut marks {
        let marking = tools.problems.as_ref();
        visibility.set_if_neq(match marking.is_some_and(|marking| marking.has(*kind)) {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
}
