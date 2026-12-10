//! The tools, each one or two calls to the app's control server. Every command is a tool
//! of its own, described by `distill_protocol`'s schema of it, the same types the app reads,
//! so the tools cannot drift from the app. The app checks what it is sent and says what is
//! wrong.

use std::{path::PathBuf, sync::OnceLock, time::Duration};

use distill_protocol::{
    CameraParams, CommandSchema, RenderParams, StatusParams, ViewParams, command_schemas, method,
    schema,
};
use serde_json::{Map, Value, json};

use crate::{base64, brp};

/// The commands, each offered as a tool.
fn commands() -> &'static [CommandSchema] {
    static COMMANDS: OnceLock<Vec<CommandSchema>> = OnceLock::new();
    COMMANDS.get_or_init(command_schemas)
}

/// The fixed views the camera tool turns to, and the keymap action that turns to each.
const VIEWS: [(&str, &str); 4] = [
    ("front", "ViewFront"),
    ("side", "ViewSide"),
    ("top", "ViewTop"),
    ("frame_all", "FrameAll"),
];

pub fn list() -> Value {
    let mut tools = vec![
        json!({
            "name": "status",
            "title": "Status",
            "description": "The open object (name, path, unsaved changes); its model's \
                bounds and the grid its SDF is sampled on, in model units; its pipeline's \
                steps in order with each one's parameters and values, compile error \
                (message and line) and step error; whether the pipeline has settled; the \
                step previewed; and the frame time.",
            "inputSchema": status_schema(),
            "outputSchema": schema::<distill_protocol::Status>(),
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "screenshot",
            "title": "Screenshot",
            "description": "An image of the app's whole window, editor included, as it is \
                now. To look at the model, use `render`.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "render",
            "title": "Render",
            "description": "An image of the result, the source mesh or both, alone and framed \
                on it, once every change made has run. The preview's mode and section show \
                as `view` set them; with a section on, it shows the model's inside. The \
                result is drawn inside its grid's outline. The app's camera does not move.",
            "inputSchema": render_schema(),
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "view",
            "title": "View",
            "description": "Sets how the preview draws the result: its mode, and a section \
                through it to see inside. Answers with how it is drawn; with nothing given, \
                it only answers.",
            "inputSchema": schema::<ViewParams>(),
        }),
        json!({
            "name": "camera",
            "title": "Camera",
            "description": "Moves the orbit camera and answers with where it is. `view` \
                turns it to a fixed view or frames everything shown; the other fields set \
                the orbit directly. With nothing given, it only answers.",
            "inputSchema": camera_schema(),
        }),
    ];
    tools.extend(commands().iter().map(|command| {
        json!({
            "name": command.name,
            "description": command.description,
            "inputSchema": command.fields,
        })
    }));
    Value::Array(tools)
}

/// The status's parameters, with waiting beside them.
fn status_schema() -> Value {
    let mut schema = schema::<StatusParams>();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.insert(
            "wait".into(),
            json!({
                "type": "boolean",
                "description": "Waits until the pipeline has settled, up to 30 seconds, \
                    before answering.",
            }),
        );
    }
    schema
}

/// The camera's parameters, with the fixed views beside them.
fn camera_schema() -> Value {
    let mut schema = schema::<CameraParams>();
    let views: Vec<&str> = VIEWS.iter().map(|(view, _)| *view).collect();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.insert(
            "view".into(),
            json!({
                "type": "string",
                "enum": views,
                "description": "A fixed view to turn to, or frame_all to fit everything \
                    shown. Applied before the other fields.",
            }),
        );
    }
    schema
}

/// The result of calling the tool `name`: its content, marked as an error if it failed.
pub fn call(name: &str, arguments: Value) -> Value {
    let arguments = without_nulls(arguments);
    let result = match name {
        "status" => status(arguments).map(structured),
        "screenshot" => image_of(method::SCREENSHOT, Map::new()),
        "render" => render(arguments),
        "view" => brp::call(method::VIEW, arguments).map(text),
        "camera" => camera(arguments),
        _ if commands().iter().any(|command| command.name == name) => command(name, arguments),
        _ => return error(format!("There is no tool {name}.")),
    };
    result.unwrap_or_else(|failure| error(failure.to_string()))
}

/// How long a tool waits for the pipeline to settle.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(30);

fn status(mut arguments: Value) -> Result<Value, brp::CallError> {
    let wait = arguments
        .as_object_mut()
        .and_then(|fields| fields.remove("wait"))
        .is_some_and(|wait| wait == true);
    if wait {
        settled()?;
    }
    brp::call(method::STATUS, arguments)
}

/// The status once the pipeline has settled, or as it is after [`SETTLE_TIMEOUT`], when
/// its `settled` is still false. Without an object open, at once.
fn settled() -> Result<Value, brp::CallError> {
    let start = std::time::Instant::now();
    loop {
        let status = brp::call(method::STATUS, json!({}))?;
        let pipeline = &status["pipeline"];
        if pipeline.is_null() || pipeline["settled"] == true || start.elapsed() > SETTLE_TIMEOUT {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Runs the command `name`. An export first waits for the pipeline to settle, so it writes
/// the result of every change made before it. A command that changes the object answers
/// once the change has run, with the status beside its outcome, so its errors are there.
fn command(name: &str, arguments: Value) -> Result<Value, brp::CallError> {
    let mut command = match arguments {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    command.insert("command".into(), name.into());
    let exports = name.starts_with("export_");
    if exports {
        settled()?;
    }
    let outcome = brp::call(method::COMMAND, Value::Object(command))?;
    if exports || name == "save" {
        return Ok(text(outcome));
    }
    Ok(text(json!({ "outcome": outcome, "status": settled()? })))
}

/// `value` as text, and as structured content for a tool with an output schema.
fn structured(value: Value) -> Value {
    let mut result = text(value.clone());
    result["structuredContent"] = value;
    result
}

/// `value` as compact JSON text: a model reads it as well without the layout, which
/// would double its length.
fn text(value: Value) -> Value {
    let text = value.to_string();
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
/// The render's parameters, but for its path: the tool answers with the image.
fn render_schema() -> Value {
    let mut schema = schema::<RenderParams>();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove("path");
    }
    schema
}

fn render(arguments: Value) -> Result<Value, brp::CallError> {
    let mut params = match arguments {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    params.remove("path");
    settled()?;
    image_of(method::RENDER, params)
}

/// The image the app writes for `method`, called with `params` and a temporary path.
fn image_of(method: &str, mut params: Map<String, Value>) -> Result<Value, brp::CallError> {
    let path = std::env::temp_dir().join(format!(
        "distill-mcp-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos())
    ));
    params.insert("path".into(), json!(path));
    brp::call(method, Value::Object(params))?;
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
        let Some((_, action)) = VIEWS.iter().find(|(name, _)| view == *name) else {
            return Ok(error(format!("There is no view {view}.")));
        };
        brp::call(method::ACTION, json!({ "action": action }))?;
        // The camera turns in the app's next frame.
        std::thread::sleep(Duration::from_millis(100));
    }
    brp::call(method::CAMERA, arguments).map(text)
}
