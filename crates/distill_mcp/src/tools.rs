//! The tools, each one or two calls to the app's control server. Their schemas restate the
//! app's methods and commands; the app checks what it is sent and says what is wrong.

use std::{path::PathBuf, time::Duration};

use serde_json::{Map, Value, json};

use crate::{base64, brp};

pub fn list() -> Value {
    json!([
        {
            "name": "status",
            "title": "Status",
            "description": "The open object (name, path, unsaved changes), its pipeline's \
                steps in order with each one's compile error (message and line) and step \
                error, the step previewed, and the frame time.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "screenshot",
            "title": "Screenshot",
            "description": "An image of the app's window: the editor, the source mesh on the \
                left of the 3D view and the result on the right. A change shows once its \
                steps have run, a frame or more after it is made.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "command",
            "title": "Command",
            "description": "Does one thing to the open object and answers with what it did, \
                or why it could not. Fields per command (steps counted from 0):\n\
                - open {path, discard_unsaved?}: opens a .distill.ron object file.\n\
                - import {path, discard_unsaved?}: a new object from an OBJ mesh, no steps.\n\
                - save {path?}: saves, by default where it was last saved.\n\
                - export_mesh {dir?}: writes the result as OBJ and STL; answers with the files.\n\
                - export_slices {dir?, kind?}: writes PNG slices; answers with the files.\n\
                - add_step {name?, script?}: adds a step at the end; answers with its index. \
                  Without a script it gets a blank one that passes the distance through.\n\
                - remove_step {step}\n\
                - move_step {step, to}\n\
                - set_enabled {step, enabled}: a step off passes its input through.\n\
                - rename_step {step, name}\n\
                - set_script {step, script}: replaces the step's script; read status for \
                  its compile error.\n\
                - set_value {step, name, value?}: sets an override parameter, or puts it \
                  back to its default without a value.\n\
                - preview {step?}: shows a step's output instead of the result.\n\
                Opening or importing over unsaved changes is refused unless discard_unsaved \
                is true. Relative paths are from the folder the app runs in.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "enum": [
                            "open", "import", "save", "export_mesh", "export_slices",
                            "add_step", "remove_step", "move_step", "set_enabled",
                            "rename_step", "set_script", "set_value", "preview"
                        ]
                    },
                    "path": { "type": "string" },
                    "discard_unsaved": { "type": "boolean" },
                    "dir": { "type": "string" },
                    "kind": {
                        "type": "string",
                        "enum": [
                            "occupancy", "signed_distance", "absolute_distance",
                            "maximum_surface_projection"
                        ]
                    },
                    "step": { "type": "integer", "minimum": 0 },
                    "to": { "type": "integer", "minimum": 0 },
                    "enabled": { "type": "boolean" },
                    "name": { "type": "string" },
                    "script": { "type": "string" },
                    "value": { "type": "number" }
                },
                "required": ["command"]
            },
        },
        {
            "name": "camera",
            "title": "Camera",
            "description": "Moves the orbit camera and answers with where it is. `view` \
                turns it to a fixed view or frames everything shown; the other fields set \
                the orbit directly: the point looked at, the distance from it, and yaw and \
                pitch in radians. With nothing given, it only answers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "view": { "type": "string", "enum": ["front", "side", "top", "frame_all"] },
                    "target": {
                        "type": "array",
                        "items": { "type": "number" },
                        "minItems": 3,
                        "maxItems": 3
                    },
                    "distance": { "type": "number", "exclusiveMinimum": 0 },
                    "yaw": { "type": "number" },
                    "pitch": { "type": "number" }
                }
            },
        },
    ])
}

/// The result of calling the tool `name`: its content, marked as an error if it failed.
pub fn call(name: &str, arguments: Value) -> Value {
    let result = match name {
        "status" => brp::call("distill/status", json!({})).map(text),
        "screenshot" => screenshot(),
        "command" => brp::call("distill/command", without_nulls(arguments)).map(text),
        "camera" => camera(without_nulls(arguments)),
        _ => return error(format!("There is no tool {name}.")),
    };
    result.unwrap_or_else(|failure| error(failure.to_string()))
}

fn text(value: Value) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
    json!({ "content": [{ "type": "text", "text": text }] })
}

fn error(message: String) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

/// `arguments` without fields set to null, which some clients send for fields left out
/// and the app refuses.
fn without_nulls(arguments: Value) -> Value {
    match arguments {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .filter(|(_, value)| !value.is_null())
                .collect::<Map<_, _>>(),
        ),
        other => other,
    }
}

/// Has the app write the window to a file of this server's, waits for it and sends it as
/// an image.
fn screenshot() -> Result<Value, brp::CallError> {
    let path = std::env::temp_dir().join(format!(
        "distill-mcp-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos())
    ));
    brp::call("distill/screenshot", json!({ "path": path }))?;
    let bytes = wait_for(&path)?;
    _ = std::fs::remove_file(&path);
    Ok(json!({
        "content": [{ "type": "image", "data": base64::encode(&bytes), "mimeType": "image/png" }]
    }))
}

/// The file at `path` once the app has written it, a frame or two after it is asked to.
fn wait_for(path: &PathBuf) -> Result<Vec<u8>, brp::CallError> {
    for _ in 0..100 {
        if let Ok(bytes) = std::fs::read(path) {
            return Ok(bytes);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(brp::CallError::Broken(format!(
        "the screenshot was not written to {} within 10 seconds",
        path.display()
    )))
}

fn camera(mut arguments: Value) -> Result<Value, brp::CallError> {
    if let Some(view) = arguments
        .as_object_mut()
        .and_then(|fields| fields.remove("view"))
    {
        let action = match view.as_str() {
            Some("front") => "ViewFront",
            Some("side") => "ViewSide",
            Some("top") => "ViewTop",
            Some("frame_all") => "FrameAll",
            _ => return Ok(error(format!("There is no view {view}."))),
        };
        brp::call("distill/action", json!({ "action": action }))?;
        // The camera turns in the app's next frame.
        std::thread::sleep(Duration::from_millis(100));
    }
    brp::call("distill/camera", arguments).map(text)
}
