//! The mesh that an export would write, drawn in place of the field, with everything that is wrong
//! with it marked. This is for finding out where the meshes that distill makes can be better.
//!
//! The mesh is made by the same code as an export, in the background, and made again whenever the
//! result changes in this mode.

use std::{collections::HashMap, ops::ControlFlow};

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_bevy::{FieldId, SdfData, SdfPipeline};
use distill_core::{MeshCheck, SdfGrid, TriangleMesh};

use crate::{
    error::UserError,
    measure::Totals,
    object::settled,
    output::Background,
    view::{
        camera::{CameraControls, MainCamera, orbit::OrbitCamera, turn::Turn},
        mode::{Mode, OFFERS_MESH_MODE, ShownIn},
    },
};
use drawing::{Drawing, MarkerMaterial, Marks, SurfaceMaterial};
pub use problems::Kind;
use problems::Problem;

mod drawing;
mod problems;

/// How close the camera goes to a problem, as a multiple of the problem's size.
const AWAY: f32 = 20.0;

/// Makes and draws the exported mesh in its mode.
pub struct ExportedViewPlugin;

impl Plugin for ExportedViewPlugin {
    fn build(&self, app: &mut App) {
        // The toolbar reads these in every build.
        app.init_resource::<ExportedView>()
            .init_resource::<MeshTools>();
        if !OFFERS_MESH_MODE {
            return;
        }
        let changed = resource_changed::<ExportedView>.or_eager(resource_changed::<MeshTools>);
        app.add_plugins(drawing::plugin).add_systems(
            Update,
            (
                put_tools_away.run_if(resource_changed::<Mode>),
                notice_change,
                make.run_if(resource_exists::<RenderDevice>.and_then(has_work)),
                (
                    look_at_picked.before(CameraControls),
                    highlight_picked,
                    show_marks,
                    show_edges,
                )
                    .run_if(changed),
            )
                .chain(),
        );
    }
}

/// The exported mesh, and how far making it has got.
#[derive(Resource, Default)]
pub struct ExportedView {
    /// Whether its edges are sharp.
    sharp_edges: bool,
    stage: Stage,
}

#[derive(Default)]
enum Stage {
    /// There is no mesh, or it is out of date.
    #[default]
    Wanted,
    Making(Background<Result<Made, UserError>>),
    Shown(Found),
    Failed(UserError),
}

/// A mesh that has been made, but is not drawn yet.
struct Made {
    drawing: Drawing,
    found: Found,
}

/// What is known about the mesh.
pub struct Found {
    pub triangles: usize,
    /// The size and volume of the mesh itself.
    pub totals: Totals,
    /// The largest of each kind comes first.
    problems: HashMap<Kind, Vec<Problem>>,
}

impl Found {
    /// How many problems of this kind there are.
    pub fn count(&self, kind: Kind) -> usize {
        self.problems[&kind].len()
    }
}

/// How far the exported mesh has got.
pub enum Progress<'a> {
    Making,
    Failed(&'a UserError),
    Done(&'a Found),
}

impl ExportedView {
    /// How far the mesh has got, with what is known about it once it is there.
    pub fn progress(&self) -> Progress<'_> {
        match &self.stage {
            Stage::Wanted | Stage::Making(_) => Progress::Making,
            Stage::Failed(error) => Progress::Failed(error),
            Stage::Shown(found) => Progress::Done(found),
        }
    }
}

/// What the user has chosen to see of the exported mesh.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct MeshTools {
    /// Whether the mesh is made with sharp edges.
    pub sharp_edges: bool,
    /// Whether the edges of its triangles are drawn.
    pub wireframe: bool,
    /// The tool that marks what is wrong, if it is on.
    pub problems: Option<Marking>,
}

impl Default for MeshTools {
    fn default() -> Self {
        Self {
            sharp_edges: false,
            wireframe: true,
            problems: None,
        }
    }
}

/// Which problems the user has asked to see. At first, none are marked.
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

/// The entity that has everything that draws the mesh below it. This is a child of the model's
/// entity, which is not drawn itself.
#[derive(Component)]
struct ExportedMesh;

/// Nothing is marked when the mode is entered again.
fn put_tools_away(mode: Res<Mode>, mut tools: ResMut<MeshTools>) {
    if *mode != Mode::Mesh && tools.problems.is_some() {
        tools.problems = None;
    }
}

/// Drops the mesh, or the work on it, once it should be made of another result or in another way.
fn notice_change(
    mut view: ResMut<ExportedView>,
    mut tools: ResMut<MeshTools>,
    results: Query<(Entity, &SdfData)>,
    mut last: Local<Option<(Entity, FieldId, SdfGrid)>>,
) {
    // `SdfData` also changes with the preview, which an export does not read. A run never writes to
    // the field that is the result, so a new result is always another field.
    let results = results.iter().next();
    let result = results.map(|(model, sdf)| (model, sdf.sdf.id(), sdf.grid));
    if *last == result && view.sharp_edges == tools.sharp_edges {
        return;
    }
    *last = result;
    view.sharp_edges = tools.sharp_edges;
    view.stage = Stage::Wanted;
    if let Some(marking) = &mut tools.problems {
        marking.picked = None;
    }
}

/// Whether [`make`] has anything to do.
fn has_work(
    mode: Res<Mode>,
    view: Res<ExportedView>,
    drawn: Query<(), With<ExportedMesh>>,
) -> bool {
    match view.stage {
        Stage::Wanted => *mode == Mode::Mesh || !drawn.is_empty(),
        Stage::Making(_) => true,
        Stage::Shown(_) | Stage::Failed(_) => false,
    }
}

/// Makes the mesh in its mode, and draws it once it is there. Leaving the mode cancels this.
fn make(world: &mut World) {
    let in_mode = *world.resource::<Mode>() == Mode::Mesh;
    let mut view = world.resource_mut::<ExportedView>();
    let sharp_edges = view.sharp_edges;
    let stage = match std::mem::take(&mut view.stage) {
        Stage::Wanted => {
            clear(world);
            match in_mode && settled(world) {
                true => match Background::mesh(world, sharp_edges, Made::of) {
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
                draw(world, made.drawing);
                Stage::Shown(made.found)
            }
            ControlFlow::Break(Err(error)) => Stage::Failed(error),
        },
        stage => stage,
    };
    world.resource_mut::<ExportedView>().stage = stage;
}

impl Made {
    fn of(mesh: TriangleMesh) -> Self {
        let found = Found {
            triangles: mesh.triangles.len(),
            totals: Totals::of_mesh(&mesh),
            problems: problems::find(&mesh, &MeshCheck::of(&mesh)),
        };
        Self {
            drawing: Drawing::new(&mesh, &found.problems),
            found,
        }
    }
}

/// Removes the mesh from the view.
fn clear(world: &mut World) {
    let mut drawn = world.query_filtered::<Entity, With<ExportedMesh>>();
    for entity in drawn.iter(world).collect::<Vec<_>>() {
        world.despawn(entity);
    }
}

fn draw(world: &mut World, drawing: Drawing) {
    let mut models = world.query_filtered::<Entity, With<SdfPipeline>>();
    let Some(model) = models.iter(world).next() else {
        return;
    };
    let parent = (ExportedMesh, ShownIn(Mode::Mesh), Transform::default());
    let parent = world.spawn((parent, ChildOf(model))).id();
    drawing.spawn(world, parent);
}

/// Moves the camera to the picked problem each time the user asks, to look at it from outside.
fn look_at_picked(
    view: Res<ExportedView>,
    tools: Res<MeshTools>,
    mut last: Local<u32>,
    drawn: Query<&GlobalTransform, With<ExportedMesh>>,
    mut orbit: Single<&mut OrbitCamera, With<MainCamera>>,
    mut turns: MessageWriter<Turn>,
) {
    let looks = tools.problems.as_ref().map_or(0, |marking| marking.looks);
    if std::mem::replace(&mut *last, looks) == looks {
        return;
    }
    let (Stage::Shown(found), Some(Picked { kind, index })) = (&view.stage, tools.picked()) else {
        return;
    };
    let (Some(problem), Some(drawn)) = (found.problems[&kind].get(index), drawn.iter().next())
    else {
        return;
    };
    orbit.look_closer(
        drawn.transform_point(problem.center),
        problem.size * drawn.scale().x * AWAY,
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

/// Draws the edges of the triangles while the wireframe is on.
fn show_edges(
    tools: Res<MeshTools>,
    surfaces: Query<&MeshMaterial3d<SurfaceMaterial>>,
    mut materials: ResMut<Assets<SurfaceMaterial>>,
) {
    let edges = f32::from(u8::from(tools.wireframe));
    for MeshMaterial3d(surface) in &surfaces {
        if let Some(mut surface) = materials.get_mut(surface)
            && surface.edges != edges
        {
            surface.edges = edges;
        }
    }
}
