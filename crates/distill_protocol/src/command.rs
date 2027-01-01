//! Commands: everything that can be done to the open object, described as data, and the outcome
//! of each.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strum::{EnumDiscriminants, EnumIter, EnumString, IntoStaticStr};

use crate::{MeshReport, Operation};

/// One thing to do to the open object. It carries everything it needs, so no dialog or question
/// follows. In JSON, its name is in `command`, such as `{"command": "set_enabled", "step": 1,
/// "enabled": false}`. Steps are counted from 0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, EnumDiscriminants)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
#[strum_discriminants(
    name(CommandKind),
    doc = "Which command, without its fields: read from and written as its name.",
    derive(EnumIter, EnumString, IntoStaticStr),
    strum(serialize_all = "snake_case")
)]
pub enum Command {
    /// Starts an object with no mesh and no steps, for steps to add shapes to. The first step
    /// reads an empty field, which has the same large distance everywhere, so `op_union(d,
    /// shape)` gives the shape. Refused while the open object has unsaved changes, unless they
    /// are to be discarded.
    New {
        /// The side of the box to work in, a cube around the origin, in model units. The default
        /// is 2. It determines the size of the voxels, so make it about as large as the model.
        /// Shapes can reach past it.
        #[serde(default)]
        size: Option<f32>,
        /// Starts the new object even if the open one has unsaved changes, which are lost.
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Opens a .distill object file in place of the open object. Refused while the open
    /// object has unsaved changes, unless they are to be discarded.
    Open {
        /// The object file. A relative path starts at the folder the client runs in.
        path: PathBuf,
        /// Opens the file even if the open object has unsaved changes, which are lost.
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Imports an OBJ, STL or glTF mesh as a new object with no steps. Refused while the open
    /// object has unsaved changes, unless they are to be discarded.
    Import {
        /// The mesh file. A relative path starts at the folder the client runs in.
        path: PathBuf,
        /// Imports the mesh even if the open object has unsaved changes, which are lost.
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Saves the object, with its pipeline and every script, as one .distill file.
    Save {
        /// Where to save the file. The .distill extension is added if it is missing. By default,
        /// the object is saved where it was last saved.
        #[serde(default)]
        path: Option<PathBuf>,
        /// Replaces files that are already there. Only set this if the user wants that. Without
        /// it, only the file of the open object is replaced, if it has not changed since
        /// it was opened or last saved.
        #[serde(default)]
        overwrite: bool,
    },
    /// Sets the size of the box in which an object with no mesh is worked on, which also sets
    /// the size of its voxels. Shapes keep their sizes and places. This cannot be undone with
    /// `undo`.
    SetBoxSize {
        /// The box's side, in model units.
        size: f32,
    },
    /// Sets how large the model is in reality, which is the size of exported meshes. The
    /// model keeps its shape, so walls and details grow with it, except for lengths that a step
    /// gives in a real unit, such as 2 mm. Other values and measurements stay in model
    /// units. If the steps leave nothing of a mesh, this is the size of the mesh itself. This
    /// cannot be undone with `undo`.
    SetSize {
        /// How long the side of the result is, in `unit`. Without it, the model has no size of
        /// its own any more, and is exported in model units.
        #[serde(default)]
        size: Option<f32>,
        /// The unit of `size`, in which distill also shows lengths. By default, millimetres.
        #[serde(default)]
        unit: Option<LengthUnit>,
        /// The side of the result that `size` is for. By default, the longest.
        #[serde(default)]
        side: Option<Side>,
    },
    /// Makes a mesh of the result and writes it to a file. Answers with the file, and with what
    /// the user has to know about its size, such as its unit, and with how sound the mesh is.
    ExportMesh {
        /// The folder to write into, which is created if it does not exist. By default, a new
        /// folder in `temp/`.
        #[serde(default)]
        dir: Option<PathBuf>,
        /// The name of the file, without an extension. By default, the object's own file name
        /// without its extension, such as `cow`.
        #[serde(default)]
        name: Option<String>,
        /// The file format. By default, STL.
        #[serde(default)]
        format: Option<MeshFormat>,
        /// Keeps the edges sharp, which the standard mesh rounds off by about half a voxel. Use it
        /// for parts that have to fit. It only works for an object that starts without a mesh, and
        /// whose steps are all scripts. If one is not, the answer says which. It takes a few
        /// seconds longer. With several steps in a row that read the model at many points, such as
        /// those that blur, it can take minutes or hours, and you cannot stop it.
        #[serde(default)]
        // Only developer builds can do this, so other builds do not tell agents about it.
        #[cfg_attr(not(feature = "distill-dev"), schemars(skip))]
        sharp_edges: bool,
        /// Replaces files that are already there. Only set this if the user wants that. Without
        /// it, only your own earlier exports from this window are replaced.
        #[serde(default)]
        overwrite: bool,
    },
    /// Writes the result as a stack of PNG slices, one for each layer of the grid, in a single
    /// zip. A kind that is only one image is written as a PNG. Answers with the file. With
    /// `unzipped`, answers with the folder and the number of slices instead. To look at the
    /// slices, ask for them unzipped.
    ExportSlices {
        /// The folder to write into, which is created if it does not exist. By default, a new
        /// folder in `temp/`.
        #[serde(default)]
        dir: Option<PathBuf>,
        /// What the slices show. By default, occupancy.
        #[serde(default)]
        kind: Option<SliceKind>,
        /// What the file names start with: `name_<kind>.zip`, and `name_<kind>_<layer>.png` for
        /// each slice. By default, the object's own file name without its extension, such as
        /// `cow`.
        #[serde(default)]
        name: Option<String>,
        /// Writes each slice as a separate file, so that it can be looked at, instead of putting
        /// them in a zip.
        #[serde(default)]
        unzipped: bool,
        /// Replaces files that are already there. Only set this if the user wants that. Without
        /// it, only your own earlier exports from this window are replaced.
        #[serde(default)]
        overwrite: bool,
    },
    /// Adds a step at the end of the pipeline. Answers with its index.
    AddStep {
        /// The step's name. By default "step N", or the name of the built-in or ready-made step.
        #[serde(default)]
        name: Option<String>,
        /// The step's WESL script, which defines `fn sdf(p: vec3<f32>, d: f32) -> f32`. By
        /// default, a blank script that passes the distance through. For the first step of an
        /// object with no mesh, the default is a script that adds a ball.
        #[serde(default)]
        script: Option<String>,
        /// The operation of a built-in step, used instead of a script.
        #[serde(default)]
        built_in: Option<Operation>,
        /// The name of a ready-made step, such as `hollow`, used instead of a script.
        /// distill://library/steps lists them. Its values start at sizes and places that suit
        /// the current model. Once added, it is a script like any other.
        #[serde(default)]
        ready_made: Option<String>,
    },
    /// Removes a step.
    RemoveStep {
        /// The step, counted from 0.
        step: usize,
    },
    /// Moves a step to another place. The steps in between shift along.
    MoveStep {
        /// The step, counted from 0.
        step: usize,
        /// The step's new place, counted from 0 in the current list.
        to: usize,
    },
    /// Switches a step on or off. A step that is off passes its input through.
    SetEnabled {
        /// The step, counted from 0.
        step: usize,
        /// Whether the step is on from now on.
        enabled: bool,
    },
    /// Renames a step.
    RenameStep {
        /// The step, counted from 0.
        step: usize,
        /// The new name. With an empty name, the step is called by its script's file name.
        name: String,
    },
    /// Replaces a step's script. A built-in step has none. The new script compiles over the next
    /// few frames. If it does not compile, the error is in the status.
    SetScript {
        /// The step, counted from 0.
        step: usize,
        /// The WESL script, which defines `fn sdf(p: vec3<f32>, d: f32) -> f32`.
        script: String,
    },
    /// Adds a module, which holds parameters and functions that several steps share. Scripts, and
    /// other modules, import from it, as in `import object::wheel::{radius, rim};`. Answers with its
    /// name. If it does not compile, the error is in the status.
    AddModule {
        /// The module's name, which no other module has: lowercase letters, digits and `_`,
        /// starting with a letter. Words that WGSL reserves, such as `layout` and `shared`, cannot
        /// be used. By default, `module_N`.
        #[serde(default)]
        name: Option<String>,
        /// The module's WESL text: `override` parameters and functions, without an `sdf`. By
        /// default, a short explanation and one parameter.
        #[serde(default)]
        text: Option<String>,
    },
    /// Replaces a module's text. Every step that uses the module runs again. If it does not compile,
    /// the error is in the status.
    SetModule {
        /// The module's name.
        name: String,
        /// The module's WESL text: `override` parameters and functions, without an `sdf`.
        text: String,
    },
    /// Renames a module. Scripts and other modules that use it are changed to import it by its new
    /// name, as part of the same change. This is refused if one that mentions the module has a
    /// syntax error.
    RenameModule {
        /// The module's name.
        name: String,
        /// Its new name, which no other module has. The same names are allowed as in add_module.
        to: String,
    },
    /// Removes a module. Steps that still import from it no longer compile.
    RemoveModule {
        /// The module's name.
        name: String,
    },
    /// Sets the values of one or more parameters, in one or more steps and modules. Each number is
    /// written into its `override` declaration in the script or module, and nothing else in it
    /// changes. A value of a module changes for every step that uses it. The values of a built-in
    /// step are set in the same way. The whole call is a single change to undo, and if any value is
    /// refused, none is set. Two kinds of value are refused: one for a parameter that the script
    /// works out, such as `a * 2.0`, and one past the `min` or `max` given in the status. Use
    /// set_script or set_module for those.
    SetValue {
        /// The values to set.
        values: Vec<NewValue>,
    },
    /// Shows a step's output in the preview instead of the result.
    Preview {
        /// The step, counted from 0. If left out, the preview shows the result.
        #[serde(default)]
        step: Option<usize>,
    },
    /// Undoes the last change to the steps or modules, whoever made it. That covers adding,
    /// removing, moving, renaming and switching steps, adding, removing and renaming modules, and
    /// editing scripts, modules and values.
    /// Opening, saving, exporting and choosing what to preview cannot be undone. Answers with the
    /// change that was undone.
    Undo,
    /// Redoes the last change that was undone. Making any other change clears what can be
    /// redone. Answers with the change that was redone.
    Redo,
}

/// A value to set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewValue {
    /// The step that has the parameter, counted from 0. Leave it out for a parameter of a module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    /// The name of the module that has the parameter, instead of a step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// The parameter's name.
    pub name: String,
    /// The parameter's value, in `unit`. For a `bool`, 0 or 1. If left out, `unit` changes and
    /// the value it has now is converted, so that the model stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The unit of `value`, for a parameter that has a `unit` in the status. The parameter keeps
    /// this unit. By default, the unit that it has now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<ValueUnit>,
}

/// A unit that the value of a parameter can be in. A length in model units grows with the model
/// when its size changes, and one in another unit does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ValueUnit {
    /// The units that the mesh itself is in.
    #[serde(rename = "model")]
    Model,
    /// A unit of the real world.
    #[serde(untagged)]
    Real(LengthUnit),
}

/// A unit that a model's size is given in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum LengthUnit {
    #[default]
    #[serde(rename = "mm")]
    Millimetres,
    #[serde(rename = "cm")]
    Centimetres,
    #[serde(rename = "m")]
    Metres,
    #[serde(rename = "in")]
    Inches,
}

/// A side of the box around a model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Whichever is the longest.
    #[default]
    Longest,
    X,
    Y,
    Z,
}

/// What a command affects, which tells a client what to look at once it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Writes the object's file, whatever its steps are doing at the time.
    Saves,
    /// Writes the result, so every change made before it should have run first.
    Exports,
    /// Changes a step, what is previewed, or the size. Every step keeps its index.
    KeepsSteps,
    /// Can change which steps there are, their order and everything in them.
    ReordersSteps,
    /// Changes the grid that the model is on.
    ResizesGrid,
    /// Replaces the open object with another.
    ReplacesObject,
}

impl CommandKind {
    /// The command's name, as given in `command`.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// What the command affects.
    pub fn effect(self) -> Effect {
        match self {
            Self::Save => Effect::Saves,
            Self::ExportMesh | Self::ExportSlices => Effect::Exports,
            Self::AddStep
            | Self::SetEnabled
            | Self::RenameStep
            | Self::SetScript
            | Self::AddModule
            | Self::SetModule
            | Self::RenameModule
            | Self::RemoveModule
            | Self::SetValue
            | Self::Preview
            | Self::SetSize => Effect::KeepsSteps,
            Self::RemoveStep | Self::MoveStep | Self::Undo | Self::Redo => Effect::ReordersSteps,
            Self::SetBoxSize => Effect::ResizesGrid,
            Self::New | Self::Open | Self::Import => Effect::ReplacesObject,
        }
    }
}

/// The outcome of a command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Outcome {
    /// The command is done, and there is nothing more to say.
    Done,
    /// The index of the step that was added.
    Step { step: usize },
    /// The name of the module that was added.
    Module { module: String },
    /// Where the object was saved.
    Saved {
        #[serde(serialize_with = "crate::paths::as_text::one")]
        #[schemars(with = "PathBuf")]
        path: PathBuf,
    },
    /// The files that were written, and the folder they are in.
    Written {
        #[serde(serialize_with = "crate::paths::as_text::one")]
        #[schemars(with = "PathBuf")]
        dir: PathBuf,
        #[serde(serialize_with = "crate::paths::as_text::several")]
        #[schemars(with = "Vec<PathBuf>")]
        files: Vec<PathBuf>,
        /// What the user has to know about the size of an exported mesh.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about_size: Option<String>,
        /// How sound each exported mesh is, in the order of `files`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        meshes: Vec<MeshReport>,
    },
    /// The folder that the slices were written into, and how many there are. They are named
    /// `<name>_<kind>_<layer>.png`.
    Slices {
        #[serde(serialize_with = "crate::paths::as_text::one")]
        #[schemars(with = "PathBuf")]
        dir: PathBuf,
        count: usize,
    },
    /// An export has started, and goes on by itself. This is its number, with which
    /// [`crate::method::EXPORT`] says whether it is done.
    Exporting { export: usize },
    /// The change that was undone.
    Undone { undone: String },
    /// The change that was redone.
    Redone { redone: String },
}

/// Which export to ask about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {
    /// The number that the command that started it answered with.
    pub export: usize,
}

/// A file format that a mesh can be written in.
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
    /// Binary STL, which holds only triangles. Slicers for 3D printers read it.
    #[default]
    Stl,
    /// Wavefront OBJ, a text format that most 3D software reads. It cannot say its unit.
    Obj,
    /// Binary glTF, for game engines, the web and other 3D software. It is always in metres, so
    /// the model has the right size everywhere.
    Gltf,
}

impl MeshFormat {
    /// The format's name in menus.
    pub fn name(self) -> &'static str {
        match self {
            Self::Stl => "STL mesh",
            Self::Obj => "OBJ mesh",
            Self::Gltf => "glTF mesh",
        }
    }

    /// The file extension of the format.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Stl => "stl",
            Self::Obj => "obj",
            Self::Gltf => "glb",
        }
    }
}

/// What PNG slices show. There is one image for each layer of the grid.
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
    /// Black inside the solid, white outside.
    #[default]
    Occupancy,
    /// Blue inside the solid, red outside, and green near the surface.
    SignedDistance,
    /// The distance to the surface, from black close to it to white far away.
    AbsoluteDistance,
    /// A single image looking down through the grid, brightest where the surface is.
    MaximumSurfaceProjection,
}

impl SliceKind {
    /// The kind's name in menus.
    pub fn name(self) -> &'static str {
        match self {
            Self::Occupancy => "Occupancy",
            Self::SignedDistance => "Signed distance",
            Self::AbsoluteDistance => "Absolute distance",
            Self::MaximumSurfaceProjection => "Max surface projection",
        }
    }
}

/// A single command: what it does, and the schema of its fields, without `command`.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSchema {
    /// Which command this is.
    pub kind: CommandKind,
    /// What the command does.
    pub description: String,
    /// The JSON schema of its fields.
    pub fields: Value,
}

/// Every command, each described separately from [`Command`]'s schema, so that a client can
/// offer each one as its own tool.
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
        assert_eq!(
            read(r#"{"command": "save"}"#),
            Command::Save {
                path: None,
                overwrite: false
            }
        );
        assert_eq!(
            read(r#"{"command": "export_slices", "kind": "signed_distance"}"#),
            Command::ExportSlices {
                dir: None,
                kind: Some(SliceKind::SignedDistance),
                name: None,
                unzipped: false,
                overwrite: false,
            }
        );
        assert_eq!(
            read(r#"{"command": "export_mesh", "name": "bust", "format": "stl"}"#),
            Command::ExportMesh {
                dir: None,
                name: Some("bust".into()),
                format: Some(MeshFormat::Stl),
                sharp_edges: false,
                overwrite: false,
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
                    step: Some(1),
                    module: None,
                    name: "a".into(),
                    value: Some(2.0),
                    unit: None,
                }]
            }
        );
        assert_eq!(
            read(r#"{"command": "add_module"}"#),
            Command::AddModule {
                name: None,
                text: None,
            }
        );
        assert_eq!(
            read(r#"{"command": "set_module", "name": "wheel", "text": "override r: f32 = 1.0;"}"#),
            Command::SetModule {
                name: "wheel".into(),
                text: "override r: f32 = 1.0;".into(),
            }
        );
        assert_eq!(
            read(r#"{"command": "rename_module", "name": "wheel", "to": "gear"}"#),
            Command::RenameModule {
                name: "wheel".into(),
                to: "gear".into(),
            }
        );
        let value = serde_json::json!({"module": "wheel", "name": "r", "value": 2.0});
        let of_module: NewValue = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(of_module.module.as_deref(), Some("wheel"));
        assert_eq!(serde_json::to_value(of_module).unwrap(), value);
        for (name, unit) in [
            ("model", ValueUnit::Model),
            ("mm", ValueUnit::Real(LengthUnit::Millimetres)),
        ] {
            let value = serde_json::json!({"step": 1, "name": "a", "value": 2.0, "unit": name});
            let read: NewValue = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(read.unit, Some(unit));
            assert_eq!(serde_json::to_value(read).unwrap(), value);
        }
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
        let module = "module_1".into();
        assert_eq!(json(Outcome::Module { module }), r#"{"module":"module_1"}"#);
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

    #[test]
    fn only_developer_builds_tell_agents_about_sharp_edges() {
        let schema = schema_of(CommandKind::ExportMesh);
        let is_told = schema.fields["properties"].get("sharp_edges").is_some();
        assert_eq!(is_told, cfg!(feature = "distill-dev"));
    }

    /// A command written as its schema describes reads back as that same command.
    #[test]
    fn what_a_schema_describes_is_what_the_app_reads() {
        let example = serde_json::json!({"command": "move_step", "step": 2, "to": 0});
        assert_eq!(
            serde_json::from_value::<Command>(example).unwrap(),
            Command::MoveStep { step: 2, to: 0 }
        );
    }
}
