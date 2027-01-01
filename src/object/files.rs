//! Opens an object file, a mesh or a blank object in place of the open object, and saves the
//! open object. Commands use [`replace_open`] and [`save_open`]. The window, which asks the user
//! about unsaved changes, uses [`Models`] and [`save`] directly.

use std::path::{Path, PathBuf};

use bevy::{camera::primitives::Aabb, ecs::system::SystemParam, prelude::*};
use distill_bevy::{
    BvhTargetMarker, FieldSource, FieldsUnavailable, Pipeline, ScriptModules, ScriptSource,
    SdfPipeline, VoxelizeTargetMarker,
};
use distill_core::{
    ModelUnit, WorkBox,
    object::{OBJECT_EXTENSION, ObjectFile, PipelineFile, SourceFile},
};

use super::{
    Actor, Editing, OpenObject, TextOf,
    drafts::Draft,
    file::{self, ObjectError, Source},
    file_name,
};
use crate::{
    error::UserError,
    files::{Mark, Writer},
    object::examples::Example,
};

/// What the editor's buttons, its keys or closing the window ask for, before the user has picked
/// a path or answered a question about unsaved changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileCommand {
    New,
    Open,
    ImportMesh,
    Save,
    SaveAs,
    Quit,
}

/// What is needed to replace and to save the open object.
#[derive(SystemParam)]
pub struct Models<'w, 's> {
    commands: Commands<'w, 's>,
    meshes: ResMut<'w, Assets<Mesh>>,
    pipelines: ResMut<'w, Assets<Pipeline>>,
    sources: ResMut<'w, Assets<ScriptSource>>,
    modules: ResMut<'w, Assets<ScriptModules>>,
    targets: Query<'w, 's, &'static SdfPipeline>,
    /// This does not exist without a window.
    editing: Option<ResMut<'w, Editing>>,
    /// This only exists if no model can be shown.
    unavailable: Option<Res<'w, FieldsUnavailable>>,
}

impl Models<'_, '_> {
    /// Fails if the GPU cannot show any model. Whoever opens an object is then told why, instead of
    /// waiting for a model that never appears. Changes left behind by a crash can still be
    /// restored, so that they can be saved.
    fn can_be_shown(&self) -> Result<(), ObjectError> {
        let why = self.unavailable.as_deref().and_then(cannot_show);
        why.map_or(Ok(()), |why| Err(ObjectError::CannotShow(why)))
    }

    /// Whether `object` has unsaved changes.
    pub fn unsaved(&self, object: &OpenObject) -> bool {
        object.unsaved(&self.pipelines, &self.sources, &self.modules)
    }

    /// `object` in its current state, including edits that are still settling in the editor, if
    /// it has unsaved changes. The edits continue to settle.
    pub fn unsaved_draft(&self, object: &OpenObject) -> Result<Option<Draft>, ObjectError> {
        let mut pipeline = object.pipeline_file(&self.pipelines, &self.sources, &self.modules)?;
        if let Some((typed_in, text)) = self.editing.as_ref().and_then(|editing| editing.typing())
            && let Some(loaded) = self.pipelines.get(&object.pipeline)
        {
            match typed_in {
                TextOf::Script(typed_in) => {
                    for (step, file) in loaded.steps.iter().zip(&mut pipeline.steps) {
                        if step.script() == Some(typed_in)
                            && let Some(script) = file.script_mut()
                        {
                            script.text = text.to_string();
                        }
                    }
                }
                TextOf::Module(all, name) => {
                    if all == object.modules()
                        && let Some(module) = pipeline.modules.get_mut(name)
                    {
                        *module = text.to_string();
                    }
                }
            }
        }
        let unsaved = object.differs_from_saved(&pipeline);
        Ok(unsaved.then(|| Draft {
            name: object.name.clone(),
            path: object.path.clone(),
            file: ObjectFile {
                pipeline,
                source: object.source.clone(),
                model_unit: object.model_unit,
            },
        }))
    }

    /// Puts edits that are still settling in the editor into `object`, because they are part of
    /// what is saved or lost.
    pub fn flush_edits(&mut self, object: Option<&mut OpenObject>) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        editing.flush(&mut self.sources, &mut self.modules);
        if let Some(object) = object
            && let Some(size) = editing.take_box_size(object.model)
            && let Err(error) = self.resize(object, size)
        {
            error!("Could not set the work box's size: {error}");
        }
    }

    /// Changes the box in which `object`, which has no mesh, is worked on. The sides become
    /// `size` model units long, and the steps stay.
    fn resize(&mut self, object: &mut OpenObject, size: f32) -> Result<(), ObjectError> {
        let source = SourceFile::Blank(WorkBox::new(size)?);
        let loaded = file::load(&source);
        let pipeline = self
            .targets
            .get(object.model)
            .cloned()
            .unwrap_or_else(|_| target(&object.pipeline, object.model_unit));
        // Use a new entity, so that nothing from the grid and the room of the old box remains on
        // it.
        self.commands.entity(object.model).despawn();
        object.model = self.spawn_model(loaded, pipeline);
        object.source = source;
        Ok(())
    }

    /// Opens the object file or imports the mesh at `path`, whose content is `contents`, in
    /// place of `old`.
    pub fn load(
        &mut self,
        command: FileCommand,
        path: &Path,
        contents: std::io::Result<Vec<u8>>,
        old: Option<&OpenObject>,
    ) -> Result<(), ObjectError> {
        self.can_be_shown()?;
        let bytes = contents?;
        let (path_saved, mark, file) = if command == FileCommand::Open {
            let file = ObjectFile::read(&bytes)?;
            (Some(absolute(path)), Some(Mark::of(&bytes)), file)
        } else {
            let (source, model_unit) = file::import(path, bytes)?;
            (
                None,
                None,
                ObjectFile {
                    pipeline: PipelineFile::default(),
                    source,
                    model_unit,
                },
            )
        };
        let draft = Draft {
            name: file_name(path),
            path: path_saved,
            file,
        };
        self.replace(old, draft, mark, true);
        Ok(())
    }

    /// Opens a copy of `example` in place of `old`. It has no file, so saving it asks where to.
    pub fn open_example(
        &mut self,
        example: &Example,
        old: Option<&OpenObject>,
    ) -> Result<(), ObjectError> {
        self.can_be_shown()?;
        let draft = Draft {
            name: example.name.into(),
            path: None,
            file: ObjectFile::read(example.file)?,
        };
        self.replace(old, draft, None, true);
        Ok(())
    }

    /// Starts an object without a mesh or steps, in place of `old`. The sides of its work box
    /// are `size` model units long, or as long as the default.
    pub fn start_blank(
        &mut self,
        size: Option<f32>,
        old: Option<&OpenObject>,
    ) -> Result<(), ObjectError> {
        self.can_be_shown()?;
        let work_box = size.map_or(Ok(WorkBox::default()), WorkBox::new)?;
        let file = ObjectFile {
            pipeline: PipelineFile::default(),
            source: SourceFile::Blank(work_box),
            model_unit: None,
        };
        let draft = Draft {
            name: BLANK_NAME.into(),
            path: None,
            file,
        };
        self.replace(old, draft, None, true);
        Ok(())
    }

    /// Puts `draft` in place of `old`. Unless it is `saved`, it has changes to save. `mark` is
    /// that of the file at its path.
    pub fn replace(
        &mut self,
        old: Option<&OpenObject>,
        draft: Draft,
        mark: Option<Mark>,
        saved: bool,
    ) {
        let Draft {
            name,
            path,
            mut file,
        } = draft;
        file::write_old_values(&mut file.pipeline.steps);
        let source = file::load(&file.source);
        if let Some(old) = old {
            self.commands.entity(old.model).despawn();
        }
        let modules = ScriptModules(file.pipeline.modules.clone());
        let modules = self.modules.add(modules);
        let steps = &file.pipeline.steps;
        let pipeline = file::pipeline_of(steps, &modules, &mut self.sources);
        let pipeline = self.pipelines.add(pipeline);
        let model = self.spawn_model(source, target(&pipeline, file.model_unit));
        if let Some(editing) = self.editing.as_mut() {
            editing.object_replaced();
        }
        self.commands.insert_resource(OpenObject {
            path,
            mark,
            name,
            saved: saved.then(|| super::Saved {
                pipeline: file.pipeline,
                box_size: file.source.box_size(),
                model_unit: file.model_unit,
            }),
            model_unit: file.model_unit,
            source: file.source,
            pipeline,
            modules,
            model,
        });
    }

    /// Spawns the entity on which `pipeline` runs, starting from `source`. The entity itself is
    /// not drawn. The result is a child of it, and in a window, so is the source mesh.
    fn spawn_model(&mut self, source: Source, pipeline: SdfPipeline) -> Entity {
        let common = (VoxelizeTargetMarker, pipeline, Visibility::Hidden);
        match source {
            Source::Mesh(mesh) => {
                let (min, max) = bounds(&mesh);
                let mesh = self.meshes.add(*mesh);
                let placement = place(min, max);
                self.commands
                    .spawn((common, BvhTargetMarker, Mesh3d(mesh), placement))
                    .id()
            }
            Source::Blank(work_box) => {
                let bounds = work_box.bounds();
                self.commands
                    .spawn((
                        common,
                        FieldSource::Blank(work_box),
                        // Bevy adds this to a mesh by itself.
                        Aabb::from_min_max(bounds.min, bounds.max),
                        place(bounds.min, bounds.max),
                    ))
                    .id()
            }
        }
    }
}

/// What runs `pipeline` on a model whose units are `model_unit` long.
fn target(pipeline: &Handle<Pipeline>, model_unit: Option<ModelUnit>) -> SdfPipeline {
    SdfPipeline {
        model_unit,
        ..SdfPipeline::new(pipeline.clone())
    }
}

/// The name of a blank object until it is saved.
const BLANK_NAME: &str = "untitled";

/// The size at which a model is shown, in world units along its longest side, whatever its own
/// units are. This only scales its transform. The grid, the scripts and the exports all use the
/// units of the mesh.
const SHOWN_SIZE: f32 = 2.0;

/// The corners of the box around `mesh`. Both are the origin if it has no vertices.
fn bounds(mesh: &Mesh) -> (Vec3, Vec3) {
    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        .and_then(|positions| positions.as_float3())
        .into_iter()
        .flatten()
        .map(|&p| (Vec3::from(p), Vec3::from(p)))
        .reduce(|(min, max), (p, _)| (min.min(p), max.max(p)))
        .unwrap_or_default()
}

/// Scales the box from `min` to `max` to [`SHOWN_SIZE`], and moves its middle to the origin,
/// where the result is drawn.
fn place(min: Vec3, max: Vec3) -> Transform {
    let longest = (max - min).max_element();
    let scale = if longest > 0.0 {
        SHOWN_SIZE / longest
    } else {
        1.0
    };
    let middle = (min + max) / 2.0 * scale;
    Transform::from_translation(-middle).with_scale(Vec3::splat(scale))
}

/// `path` from the root, so that it means the same to a client that runs in another folder. It
/// stays as it is in a browser, which has no folders.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Whether `path` has the name of an object file, as opposed to a mesh.
pub fn is_object_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(OBJECT_EXTENSION))
}

/// Why `command` failed for `path`, as text for the user.
pub fn failure(command: FileCommand, path: &Path, error: &ObjectError) -> String {
    let verb = match command {
        FileCommand::New => "start",
        FileCommand::Open => "open",
        FileCommand::ImportMesh => "import",
        _ => "save",
    };
    format!("Could not {verb} {}: {error}", path.display())
}

/// Why the GPU cannot show any object, as text for the user. An app that does not use a GPU can
/// still open objects.
pub fn cannot_show(unavailable: &FieldsUnavailable) -> Option<String> {
    let FieldsUnavailable::Unsupported(why) = unavailable else {
        return None;
    };
    Some(format!(
        "the graphics chip cannot do what distill needs to show models. Updating its driver may \
         help. Otherwise, try another computer. ({why})"
    ))
}

/// Why an object without a mesh could not be started, as text for the user.
pub fn not_started(error: &ObjectError) -> String {
    format!("Could not start an object: {error}")
}

/// What to put in place of the open object.
#[derive(Clone, Debug)]
pub enum NewObject {
    /// An object without a mesh. The sides of its work box are `size` model units long, or as
    /// long as the default.
    Blank { size: Option<f32> },
    /// The object in a file.
    File(PathBuf),
    /// An object without steps, from the mesh in a file.
    Mesh(PathBuf),
}

/// Opens or starts `new` in place of the open object. If that has unsaved changes, this fails
/// unless they are to be discarded.
pub fn replace_open(
    In((new, discard_unsaved)): In<(NewObject, bool)>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
) -> Result<(), UserError> {
    models.flush_edits(object.as_deref_mut());
    let object = object.as_deref();
    if !discard_unsaved
        && let Some(object) = object
        && models.unsaved(object)
    {
        return Err(UserError::new(format!(
            "{} has unsaved changes: save it first, or discard them.",
            object.name
        )));
    }
    let mut load = |command: FileCommand, path: &Path| {
        models
            .load(command, path, std::fs::read(path), object)
            .map_err(|error| failure(command, path, &error))
    };
    match new {
        NewObject::File(path) => load(FileCommand::Open, &path),
        NewObject::Mesh(path) => load(FileCommand::ImportMesh, &path),
        NewObject::Blank { size } => models
            .start_blank(size, object)
            .map_err(|error| not_started(&error)),
    }
    .map_err(UserError::new)
}

/// Saves the open object for `by`, including edits that are still settling. See [`save`] for
/// where to, and for when it may `overwrite` a file. Returns the path of the file.
pub fn save_open(
    In((path, by, overwrite)): In<(Option<PathBuf>, Actor, bool)>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
) -> Result<PathBuf, UserError> {
    models.flush_edits(object.as_deref_mut());
    save(object.as_deref_mut(), path, &models, by, overwrite)
}

/// Sets the size of the open object's work box, so that its sides are `size` model units long.
/// The steps and the history stay. Only an object without a mesh has a work box.
pub fn set_box_size(
    In(size): In<f32>,
    object: Option<ResMut<OpenObject>>,
    mut models: Models,
) -> Result<(), UserError> {
    let mut object = object.ok_or_else(|| UserError::new("No object is open."))?;
    if object.box_size().is_none() {
        return Err(UserError::new(format!(
            "{} has a mesh, which sets its size: only an object without one has a work box.",
            object.name
        )));
    }
    models
        .resize(&mut object, size)
        .map_err(|error| UserError::new(format!("Could not set the size: {error}")))?;
    Ok(())
}

/// Saves `object` at `path`, or where it was last saved. If `path` does not have the extension
/// of an object file, it is added. An agent only replaces the object's own file, and only if it
/// is as it was, unless it is to `overwrite` any. Returns the path of the file.
pub fn save(
    object: Option<&mut OpenObject>,
    path: Option<PathBuf>,
    models: &Models,
    by: Actor,
    overwrite: bool,
) -> Result<PathBuf, UserError> {
    let object = object.ok_or_else(|| UserError::new("No object is open."))?;
    let mut path = path.or_else(|| object.path.clone()).ok_or_else(|| {
        UserError::new(format!(
            "{} has not been saved yet: give a path to save it at.",
            object.name
        ))
    })?;
    path = absolute(&path);
    if !is_object_file(&path) {
        path.as_mut_os_string().push(format!(".{OBJECT_EXTENSION}"));
    }
    let own_file = object.path.clone().zip(object.mark);
    let mut writer = Writer::of(by, overwrite, own_file.into_iter().collect());
    writer.claim([path.clone()])?;
    object
        .save(
            path.clone(),
            &writer,
            &models.pipelines,
            &models.sources,
            &models.modules,
        )
        .map_err(|error| UserError::new(failure(FileCommand::Save, &path, &error)))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use distill_bevy::PipelineStep;

    use super::*;
    use crate::object::{Drafts, OpenText, drafts::RestoreDraft};

    /// If the object counted as having no changes, its recovery copy would be removed.
    #[test]
    fn an_object_that_cannot_be_read_may_have_changes() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Pipeline>>();
        world.init_resource::<Assets<ScriptSource>>();
        world.init_resource::<Assets<ScriptModules>>();
        world.init_resource::<Messages<RestoreDraft>>();
        let unsaved = |world: &mut World| {
            let look = |drafts: Drafts| drafts.unsaved().map(|draft| draft.is_some());
            world.run_system_once(look).unwrap()
        };
        assert!(matches!(unsaved(&mut world), Ok(false)));
        world
            .run_system_once(|mut models: Models| models.start_blank(None, None).unwrap())
            .unwrap();
        assert!(matches!(unsaved(&mut world), Ok(false)));

        let pipeline = world.resource::<OpenObject>().pipeline.clone();
        let mut pipelines = world.resource_mut::<Assets<Pipeline>>();
        let no_script = PipelineStep::new(Handle::default());
        pipelines.get_mut(&pipeline).unwrap().steps.push(no_script);
        assert!(unsaved(&mut world).is_err());
    }

    #[test]
    fn an_agent_replaces_the_open_objects_file_only_while_it_is_as_it_was() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Pipeline>>();
        world.init_resource::<Assets<ScriptSource>>();
        world.init_resource::<Assets<ScriptModules>>();
        let folder = std::env::temp_dir().join(format!("distill-agent-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let [mine, theirs] = ["mine.distill", "theirs.distill"].map(|name| folder.join(name));
        std::fs::write(&theirs, "theirs").unwrap();
        let replace = |world: &mut World, new: NewObject| {
            let ran = world.run_system_once_with(replace_open, (new, true));
            ran.unwrap().unwrap();
        };
        let save = |world: &mut World, path: Option<&PathBuf>, by: Actor, overwrite: bool| {
            let ran = world.run_system_once_with(save_open, (path.cloned(), by, overwrite));
            ran.unwrap().map_err(|error| error.to_string())
        };
        let world = &mut world;
        replace(world, NewObject::Blank { size: None });

        save(world, Some(&mine), Actor::Agent, false).unwrap();
        // The user and the agent take turns in one window.
        save(world, None, Actor::You, false).unwrap();
        save(world, None, Actor::Agent, false).unwrap();
        let refused = save(world, Some(&theirs), Actor::Agent, false).unwrap_err();
        assert!(refused.contains("exists already"), "{refused}");
        assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");

        // The file is the object's from the moment it is opened.
        replace(world, NewObject::File(mine.clone()));
        save(world, None, Actor::Agent, false).unwrap();
        // Another window saves to it.
        std::fs::write(&mine, "newer").unwrap();
        let refused = save(world, None, Actor::Agent, false).unwrap_err();
        assert!(refused.contains("has changed"), "{refused}");
        assert_eq!(std::fs::read(&mine).unwrap(), b"newer");
        save(world, None, Actor::Agent, true).unwrap();
        save(world, None, Actor::Agent, false).unwrap();

        std::fs::remove_file(&mine).unwrap();
        save(world, None, Actor::Agent, false).unwrap();
        assert!(mine.exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A copy for after a crash has what is still being typed in a module, and the object does not yet.
    #[test]
    fn a_draft_has_what_is_still_being_typed_in_a_module() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Pipeline>>();
        world.init_resource::<Assets<ScriptSource>>();
        world.init_resource::<Assets<ScriptModules>>();
        world.init_resource::<Editing>();
        world
            .run_system_once(|mut models: Models| models.start_blank(None, None).unwrap())
            .unwrap();
        let wheel = "wheel".to_string();
        let all = world.resource::<OpenObject>().modules().clone();
        let mut modules = world.resource_mut::<Assets<ScriptModules>>();
        let mut texts = modules.get_mut(&all).unwrap();
        texts.0.insert(wheel.clone(), "before".to_string());
        drop(texts);
        let mut open = OpenText::new(TextOf::Module(all.clone(), wheel.clone()));
        open.text = Some("typed".to_string());
        open.edited_at = Some(0.0);
        world.resource_mut::<Editing>().open = Some(open);

        let draft = world
            .run_system_once(|models: Models, object: Res<OpenObject>| {
                models.unsaved_draft(&object).unwrap()
            })
            .unwrap();

        let drafted = draft.expect("it is not saved").file.pipeline.modules;
        assert_eq!(drafted[&wheel], "typed");
        let modules = world.resource::<Assets<ScriptModules>>();
        assert_eq!(modules.get(&all).unwrap().0[&wheel], "before");
    }

    /// A size that is still being typed is part of what is saved, or of what the user is asked
    /// about.
    #[test]
    fn a_work_box_size_still_being_typed_is_put_in() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Pipeline>>();
        world.init_resource::<Assets<ScriptSource>>();
        world.init_resource::<Assets<ScriptModules>>();
        world.init_resource::<Editing>();
        world
            .run_system_once(|mut models: Models| models.start_blank(None, None).unwrap())
            .unwrap();
        let typed_on = world.resource::<OpenObject>().model;
        world.resource_mut::<Editing>().hold_box_size(typed_on, 5.0);

        world
            .run_system_once(|mut models: Models, mut object: ResMut<OpenObject>| {
                models.flush_edits(Some(&mut *object));
                assert!(models.unsaved(&object));
            })
            .unwrap();

        let object = world.resource::<OpenObject>();
        assert_eq!(object.box_size(), Some(5.0));
        assert_ne!(object.model, typed_on);
        assert!(world.get_entity(typed_on).is_err(), "the old one is gone");
        assert!(world.get::<SdfPipeline>(object.model).is_some());
    }
}
