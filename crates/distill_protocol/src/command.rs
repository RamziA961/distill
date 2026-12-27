//! Commands: everything that can be done to the open object, as data, and what each did.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strum::{EnumDiscriminants, EnumIter, EnumString, IntoStaticStr};

use crate::Operation;

/// One thing to do to the open object, with everything it needs: no dialog or question is
/// left to ask. Written as JSON with its name in `command`, such as
/// `{"command": "set_enabled", "step": 1, "enabled": false}`. Steps are counted from 0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, EnumDiscriminants)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
#[strum_discriminants(
    name(CommandKind),
    doc = "Which command, without its fields: read from and written as its name.",
    derive(EnumIter, EnumString, IntoStaticStr),
    strum(serialize_all = "snake_case")
)]
pub enum Command {
    /// Starts an object with no mesh and no steps, for steps to add shapes to: the first
    /// reads a field with nothing in it, the same large distance everywhere, so
    /// `op_union(d, shape)` gives the shape. Refused while the open object has unsaved
    /// changes, unless they are to be discarded.
    New {
        /// The side of the box to work in, a cube about the origin, in model units: 2 by
        /// default. It sets the voxels' size, so give it about the model's size. Shapes can
        /// reach past it.
        #[serde(default)]
        size: Option<f32>,
        /// Starts it even though the open object has unsaved changes, losing them.
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Opens a .distill object file in place of the open object. Refused while the open
    /// object has unsaved changes, unless they are to be discarded.
    Open {
        /// The object file, relative to the folder the app runs in or absolute.
        path: PathBuf,
        /// Opens even though the open object has unsaved changes, losing them.
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Imports an OBJ, STL or glTF mesh as a new object with no steps. Refused while the open object has
    /// unsaved changes, unless they are to be discarded.
    Import {
        /// The mesh file, relative to the folder the app runs in or absolute.
        path: PathBuf,
        /// Imports even though the open object has unsaved changes, losing them.
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Saves the object, with its pipeline and every script, as one .distill file.
    Save {
        /// Where to save it, given the .distill extension if it lacks it. By default,
        /// where it was last saved.
        #[serde(default)]
        path: Option<PathBuf>,
    },
    /// Sets the size of the box an object with no mesh is worked on in, and so its voxels'.
    /// Shapes keep their sizes and places. Not a change to undo.
    SetBoxSize {
        /// The box's side, in model units.
        size: f32,
    },
    /// Meshes the result and writes it as a file. Answers with the file.
    ExportMesh {
        /// The folder to write into, made if missing. By default a new folder in `temp/`.
        #[serde(default)]
        dir: Option<PathBuf>,
        /// What to call the file, without an extension. By default the object's file name
        /// without its extension, such as `cow`.
        #[serde(default)]
        name: Option<String>,
        /// The format to write. By default STL.
        #[serde(default)]
        format: Option<MeshFormat>,
    },
    /// Writes the result as a stack of PNG slices, one per layer of the grid, together in a
    /// zip, or as a PNG for a kind that is one image. Answers with the file, or when `unzipped`
    /// with the folder and how many slices it holds. To look at slices, ask for them unzipped.
    ExportSlices {
        /// The folder to write into, made if missing. By default a new folder in `temp/`.
        #[serde(default)]
        dir: Option<PathBuf>,
        /// What the slices show. By default, occupancy.
        #[serde(default)]
        kind: Option<SliceKind>,
        /// What to start the names with: `name_<kind>.zip`, and `name_<kind>_<layer>.png` for
        /// each slice. By default the object's file name without its extension, such as `cow`.
        #[serde(default)]
        name: Option<String>,
        /// Write each slice as a file of its own, to be looked at, rather than in a zip.
        #[serde(default)]
        unzipped: bool,
    },
    /// Adds a step at the end of the pipeline. Answers with its index.
    AddStep {
        /// The step's name. By default "step N", or what a built-in or ready-made step does.
        #[serde(default)]
        name: Option<String>,
        /// The step's WESL script, defining `fn sdf(p: vec3<f32>, d: f32) -> f32`. By
        /// default a blank script that passes the distance through, or, as the first step of
        /// an object with no mesh, one that adds a ball.
        #[serde(default)]
        script: Option<String>,
        /// What a built-in step does, in place of a script.
        #[serde(default)]
        built_in: Option<Operation>,
        /// The name of a step that comes ready made, such as `hollow`, in place of a script.
        /// distill://library/steps lists them. Its values start at sizes and places that suit
        /// the model as it is, and it is a script like any other from then on.
        #[serde(default)]
        ready_made: Option<String>,
    },
    /// Removes a step.
    RemoveStep {
        /// The step, counted from 0.
        step: usize,
    },
    /// Moves a step to another place, the steps between shifting along.
    MoveStep {
        /// The step, counted from 0.
        step: usize,
        /// Where it goes, counted from 0 in the list as it is now.
        to: usize,
    },
    /// Switches a step on or off. A step off passes its input through.
    SetEnabled {
        /// The step, counted from 0.
        step: usize,
        enabled: bool,
    },
    /// Names a step.
    RenameStep {
        /// The step, counted from 0.
        step: usize,
        /// Its new name; an empty name leaves it going by its script's file.
        name: String,
    },
    /// Replaces a step's script; a built-in step has none. It compiles over the next frames;
    /// its compile error, if any, is in the status.
    SetScript {
        /// The step, counted from 0.
        step: usize,
        /// The WESL script, defining `fn sdf(p: vec3<f32>, d: f32) -> f32`.
        script: String,
    },
    /// Sets parameters of steps, one or several at once: writes each number into its `override`
    /// declaration in the step's script, and changes nothing else there. The values of a built-in
    /// step are set the same way. One change to undo.
    /// If any is refused, none is set. A parameter the script works out, such as `a * 2.0`, is
    /// refused, as is a value past the `min` or `max` it has in the status: change those with
    /// set_script.
    SetValue { values: Vec<NewValue> },
    /// Shows a step's output in the preview instead of the result.
    Preview {
        /// The step, counted from 0. Left out, the preview shows the result.
        #[serde(default)]
        step: Option<usize>,
    },
    /// Takes back the last change to the steps, whoever made it: added, removed, moved,
    /// renamed or switched steps, scripts and values. Opening, saving, exporting and what is
    /// previewed are not changes to undo. Answers with the change taken back.
    Undo,
    /// Puts back the last change undone. Any other change since clears what can be redone.
    /// Answers with the change put back.
    Redo,
}

/// A value to set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewValue {
    /// The step, counted from 0.
    pub step: usize,
    /// The parameter's name.
    pub name: String,
    /// Its value: 0 or 1 for a `bool`.
    pub value: f64,
}

/// What a command bears on, and so what a client should look at once it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Writes the object's file, whatever its steps are doing.
    Saves,
    /// Writes the result, so every change before it should have run.
    Exports,
    /// Changes a step, or what is previewed, and leaves every step's index as it was.
    KeepsSteps,
    /// Can change which steps there are, their order and all they hold.
    ReordersSteps,
    /// Changes the grid the model is on.
    ResizesGrid,
    /// Puts another object in place of the open one.
    ReplacesObject,
}

impl CommandKind {
    /// Its name, as in `command`.
    pub fn name(self) -> &'static str {
        self.into()
    }

    pub fn effect(self) -> Effect {
        match self {
            Self::Save => Effect::Saves,
            Self::ExportMesh | Self::ExportSlices => Effect::Exports,
            Self::AddStep
            | Self::SetEnabled
            | Self::RenameStep
            | Self::SetScript
            | Self::SetValue
            | Self::Preview => Effect::KeepsSteps,
            Self::RemoveStep | Self::MoveStep | Self::Undo | Self::Redo => Effect::ReordersSteps,
            Self::SetBoxSize => Effect::ResizesGrid,
            Self::New | Self::Open | Self::Import => Effect::ReplacesObject,
        }
    }
}

/// What a command did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Outcome {
    /// Done, with nothing more to say.
    Done,
    /// The step added.
    Step { step: usize },
    /// Where the object was saved.
    Saved { path: PathBuf },
    /// The files written, and the folder they are in.
    Written { dir: PathBuf, files: Vec<PathBuf> },
    /// The folder slices were written into, named `<name>_<kind>_<layer>.png`, and how
    /// many.
    Slices { dir: PathBuf, count: usize },
    /// The change undo took back.
    Undone { undone: String },
    /// The change redo put back.
    Redone { redone: String },
}

/// A file format a mesh is written in.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    feature = "clap",
    derive(clap::ValueEnum),
    value(rename_all = "snake_case")
)]
pub enum MeshFormat {
    /// Binary STL: triangles alone, as slicers for 3D printers read.
    #[default]
    Stl,
    /// Wavefront OBJ, as text: triangles that share their corners.
    Obj,
}

impl MeshFormat {
    /// What the format is called where it is picked.
    pub fn name(self) -> &'static str {
        match self {
            Self::Stl => "STL mesh",
            Self::Obj => "OBJ mesh",
        }
    }

    /// The extension of a file in it.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Stl => "stl",
            Self::Obj => "obj",
        }
    }
}

/// What PNG slices show, one image per layer of the grid.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    feature = "clap",
    derive(clap::ValueEnum),
    value(rename_all = "snake_case")
)]
pub enum SliceKind {
    /// White outside the surface, black inside.
    #[default]
    Occupancy,
    /// Blue inside, red outside, green near the surface.
    SignedDistance,
    /// The distance to the surface, from black near it to white far away.
    AbsoluteDistance,
    /// One image looking down the grid, brightest where the surface is.
    MaximumSurfaceProjection,
}

impl SliceKind {
    /// What the kind is called where it is picked.
    pub fn name(self) -> &'static str {
        match self {
            Self::Occupancy => "Occupancy",
            Self::SignedDistance => "Signed distance",
            Self::AbsoluteDistance => "Absolute distance",
            Self::MaximumSurfaceProjection => "Max surface projection",
        }
    }
}

/// One command, what it does and the schema of its fields, without `command`.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSchema {
    pub kind: CommandKind,
    pub description: String,
    pub fields: Value,
}

/// Every command, each described on its own from [`Command`]'s schema, so a client can
/// offer each as a tool of its own.
pub fn command_schemas() -> Vec<CommandSchema> {
    let schema = crate::schema::<Command>();
    let variants = schema
        .get("oneOf")
        .and_then(Value::as_array)
        .expect("an enum tagged by `command` is a choice of objects");
    variants
        .iter()
        .map(|variant| {
            let mut fields = variant.clone();
            let fields_map = fields.as_object_mut().expect("each command is an object");
            let description = fields_map
                .remove("description")
                .and_then(|description| description.as_str().map(str::to_string))
                .unwrap_or_default();
            let properties = fields_map
                .get_mut("properties")
                .and_then(Value::as_object_mut)
                .expect("each command has its tag among its properties");
            let kind = properties
                .remove("command")
                .and_then(|tag| tag.get("const")?.as_str()?.parse().ok())
                .expect("each command's tag is its name");
            if let Some(required) = fields_map.get_mut("required").and_then(Value::as_array_mut) {
                required.retain(|field| field != "command");
            }
            CommandSchema {
                kind,
                description,
                fields,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;

    use super::*;

    fn read(json: &str) -> Command {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json}: {error}"))
    }

    #[test]
    fn commands_read_from_json() {
        assert_eq!(
            read(r#"{"command": "set_enabled", "step": 1, "enabled": false}"#),
            Command::SetEnabled {
                step: 1,
                enabled: false
            }
        );
        assert_eq!(
            read(r#"{"command": "new", "size": 4}"#),
            Command::New {
                size: Some(4.0),
                discard_unsaved: false
            }
        );
        assert_eq!(read(r#"{"command": "save"}"#), Command::Save { path: None });
        assert_eq!(
            read(r#"{"command": "export_slices", "kind": "signed_distance"}"#),
            Command::ExportSlices {
                dir: None,
                kind: Some(SliceKind::SignedDistance),
                name: None,
                unzipped: false,
            }
        );
        assert_eq!(
            read(r#"{"command": "export_mesh", "name": "bust", "format": "stl"}"#),
            Command::ExportMesh {
                dir: None,
                name: Some("bust".into()),
                format: Some(MeshFormat::Stl),
            }
        );
        assert_eq!(
            read(r#"{"command": "preview"}"#),
            Command::Preview { step: None }
        );
        assert_eq!(read(r#"{"command": "undo"}"#), Command::Undo);
        assert_eq!(
            read(r#"{"command": "set_value", "values": [{"step": 1, "name": "a", "value": 2}]}"#),
            Command::SetValue {
                values: vec![NewValue {
                    step: 1,
                    name: "a".into(),
                    value: 2.0
                }]
            }
        );
    }

    #[test]
    fn unknown_commands_and_fields_are_refused() {
        assert!(serde_json::from_str::<Command>(r#"{"command": "explode"}"#).is_err());
        assert!(
            serde_json::from_str::<Command>(r#"{"command": "remove_step", "stpe": 1}"#).is_err()
        );
    }

    #[test]
    fn outcomes_write_as_plain_json() {
        let json = |outcome| serde_json::to_string(&outcome).unwrap();
        assert_eq!(json(Outcome::Done), "null");
        assert_eq!(json(Outcome::Step { step: 2 }), r#"{"step":2}"#);
        assert_eq!(
            json(Outcome::Undone {
                undone: "Added base".into()
            }),
            r#"{"undone":"Added base"}"#
        );
    }

    fn schema_of(kind: CommandKind) -> CommandSchema {
        command_schemas()
            .into_iter()
            .find(|schema| schema.kind == kind)
            .unwrap_or_else(|| panic!("no schema for {kind:?}"))
    }

    #[test]
    fn every_command_has_a_schema_of_its_own() {
        let described: Vec<_> = command_schemas().into_iter().map(|s| s.kind).collect();
        assert_eq!(described, CommandKind::iter().collect::<Vec<_>>());
    }

    #[test]
    fn a_commands_schema_holds_its_fields_and_doc_without_its_tag() {
        let schema = schema_of(CommandKind::MoveStep);
        assert!(schema.description.starts_with("Moves a step"), "{schema:?}");
        let properties = schema.fields["properties"].as_object().unwrap();
        assert!(properties.contains_key("step") && properties.contains_key("to"));
        assert!(!properties.contains_key("command"));
        assert_eq!(schema.fields["type"], "object");
        assert_eq!(schema.fields["required"], serde_json::json!(["step", "to"]));
    }

    #[test]
    fn types_a_command_uses_are_written_out_in_place() {
        let schema = schema_of(CommandKind::ExportSlices);
        let text = schema.fields.to_string();
        assert!(text.contains("signed_distance"), "{text}");
        assert!(!text.contains("$ref"), "{text}");
    }

    /// Every command a schema describes reads back as that command.
    #[test]
    fn what_a_schema_describes_is_what_the_app_reads() {
        let example = serde_json::json!({"command": "move_step", "step": 2, "to": 0});
        assert_eq!(
            serde_json::from_value::<Command>(example).unwrap(),
            Command::MoveStep { step: 2, to: 0 }
        );
    }
}
