//! The tools, each one or two calls to the app's control server, but for `guide`, which reads
//! this server's own pages. Every command is a tool
//! of its own, described by `distill_protocol`'s schema of it, the same types the app reads,
//! so the tools cannot drift from the app. The app checks what it is sent and says what is
//! wrong.

use std::{path::PathBuf, sync::Arc, time::Duration};

use distill_protocol::{
    CameraParams, CommandKind, Effect, MeasureParams, RenderParams, StatusParams, ViewParams,
    command_schemas, method, schema,
};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};
use serde_json::{Map, Value, json};

use crate::{base64, brp, guides, reply::Reply, resources};

/// The fixed views the camera tool turns to, and the keymap action that turns to each.
const VIEWS: [(&str, &str); 4] = [
    ("front", "ViewFront"),
    ("side", "ViewSide"),
    ("top", "ViewTop"),
    ("frame_all", "FrameAll"),
];

pub fn list() -> Vec<Tool> {
    let read_only = ToolAnnotations::new().read_only(true);
    let mut tools = vec![
        Tool::new(
            "guide",
            "Reads pages of the modelling guides and the script library, by their \
                `distill://` addresses. Without any, the guide to read before modelling, \
                which lists the others by when to read them. Ask for all you need at once. \
                The same pages are resources: read each one way only.",
            object(guide_schema()),
        )
        .with_title("Guide")
        .with_annotations(read_only.clone()),
        Tool::new(
            "status",
            "The open object (name, path, unsaved changes); its model's bounds and the grid \
                its SDF is sampled on, in model units; its pipeline's steps in order with \
                each one's parameters and values, compile error (message and line) and step \
                error; whether the pipeline has settled; the step previewed; and the frame \
                time.",
            object(status_schema()),
        )
        .with_title("Status")
        .with_raw_output_schema(object(schema::<distill_protocol::Status>()))
        .with_annotations(read_only.clone()),
        Tool::new(
            "screenshot",
            "An image of the app's whole window, editor included, as it is now. To look at \
                the model, use `render`.",
            object(json!({ "type": "object", "properties": {} })),
        )
        .with_title("Screenshot")
        .with_annotations(read_only.clone()),
        Tool::new(
            "render",
            "An image of the result, the source mesh or both, alone and framed on it, once \
                every change made has run. The preview's mode and section show as `view` set \
                them; with a section on, it shows the model's inside. `region` looks closely at \
                one part, sharper and cheaper than a larger image. The app's camera does not \
                move.",
            object(render_schema()),
        )
        .with_title("Render")
        .with_annotations(read_only.clone()),
        Tool::new(
            "measure",
            "Measures the model once every change made has run, in model units: the box \
                around the solid within each region (open sides left out, so a slab or a \
                half), every place each ray crosses the surface, nearest first (a height \
                map, where to sit a part, the thickness of each wall it passes), the distance to the surface at \
                points (negative inside, so how deep), the solid's volume (`volume: true`; material used, what a \
                hollow saves), and its shape as a whole (`shape: true`; how many pieces it is \
                in, what it rests on, its size from bottom to top). `step` measures the model as \
                that step leaves it rather than the result. Ask many at once.",
            object(schema::<MeasureParams>()),
        )
        .with_title("Measure")
        .with_raw_output_schema(object(schema::<distill_protocol::Measurement>()))
        .with_annotations(read_only),
        Tool::new(
            "view",
            "Sets how the preview draws the result: its mode, and a section through it to \
                see inside. Answers with how it is drawn; with nothing given, it only answers.",
            object(schema::<ViewParams>()),
        )
        .with_title("View"),
        Tool::new(
            "camera",
            "Moves the orbit camera and answers with where it is. `view` turns it to a fixed \
                view or frames everything shown; the other fields set the orbit directly. \
                With nothing given, it only answers.",
            object(camera_schema()),
        )
        .with_title("Camera"),
    ];
    // Every command is a tool of its own.
    tools.extend(command_schemas().into_iter().map(|command| {
        Tool::new(
            command.kind.name(),
            command.description,
            object(command.fields),
        )
    }));
    tools
}

/// A schema as the object a tool holds; a schema is always an object.
fn object(schema: Value) -> Arc<JsonObject> {
    match schema {
        Value::Object(fields) => Arc::new(fields),
        _ => Arc::default(),
    }
}

fn guide_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "pages": {
                "type": "array",
                "items": { "type": "string" },
                "description": "The addresses to read, such as distill://skill/modelling, \
                    distill://library/script or distill://library/sdf.",
            },
        },
        "additionalProperties": false,
    })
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
pub fn call(name: &str, arguments: Value) -> CallToolResult {
    let arguments = without_nulls(arguments);
    let result = match name {
        "guide" => return guide(&arguments),
        "status" => status(arguments).map(CallToolResult::structured),
        "screenshot" => image_of(method::SCREENSHOT, Map::new()),
        "render" => render(arguments),
        "view" => brp::call(method::VIEW, arguments).map(text),
        "measure" => settled()
            .and_then(|_| brp::call(method::MEASURE, arguments))
            .map(CallToolResult::structured),
        "camera" => camera(arguments),
        _ => match name.parse() {
            Ok(kind) => command(kind, arguments),
            Err(_) => return error(format!("There is no tool {name}.")),
        },
    };
    result.unwrap_or_else(|failure| error(failure.to_string()))
}

/// The pages asked for, each under its address, with why in place of any that cannot be read.
/// An error only if none can.
fn guide(arguments: &Value) -> CallToolResult {
    let asked: Vec<&str> = match &arguments["pages"] {
        Value::Array(pages) => pages.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let asked = match asked.is_empty() {
        true => vec![guides::FIRST_PAGE],
        false => asked,
    };
    let pages: Vec<_> = asked.iter().map(|uri| resources::page(uri)).collect();
    let none_read = pages.iter().all(Result::is_err);
    let content = (asked.iter().zip(pages))
        .map(|(uri, page)| {
            let page = page.unwrap_or_else(|why| format!("Not read: {why}"));
            ContentBlock::text(format!("<!-- {uri} -->\n{page}"))
        })
        .collect();
    match none_read {
        true => CallToolResult::error(content),
        false => CallToolResult::success(content),
    }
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

/// Runs the command `kind`. An export first waits for the pipeline to settle, so it writes
/// the result of every change made before it. A command that changes the object answers
/// once the change has run, with a [`Reply`], so its errors are there.
fn command(kind: CommandKind, arguments: Value) -> Result<CallToolResult, brp::CallError> {
    let mut command = match arguments {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    command.insert("command".into(), kind.name().into());
    if kind.effect() == Effect::Exports {
        settled()?;
    }
    let outcome = when_ready(&Value::Object(command))?;
    if matches!(kind.effect(), Effect::Saves | Effect::Exports) {
        return Ok(text(outcome));
    }
    let status = serde_json::from_value(settled()?)
        .map_err(|error| brp::CallError::Broken(error.to_string()))?;
    let reply = json!(Reply::new(kind.effect(), outcome, status));
    Ok(text(reply))
}

/// Sends `command`, again while the app is not ready for it, for up to [`SETTLE_TIMEOUT`].
fn when_ready(command: &Value) -> Result<Value, brp::CallError> {
    let start = std::time::Instant::now();
    loop {
        match brp::call(method::COMMAND, command.clone()) {
            Err(brp::CallError::NotReady(_)) if start.elapsed() < SETTLE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            answer => return answer,
        }
    }
}

/// `value` as compact JSON text: a model reads it as well without the layout, which
/// would double its length.
fn text(value: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())])
}

fn error(message: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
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

/// The render's parameters, but for its path: the tool answers with the image.
fn render_schema() -> Value {
    let mut schema = schema::<RenderParams>();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove("path");
    }
    schema
}

fn render(arguments: Value) -> Result<CallToolResult, brp::CallError> {
    let mut params = match arguments {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    params.remove("path");
    settled()?;
    image_of(method::RENDER, params)
}

/// The image the app writes for `method`, called with `params` and a path of this
/// server's: waits for the file and sends it as an image.
fn image_of(
    method: &str,
    mut params: Map<String, Value>,
) -> Result<CallToolResult, brp::CallError> {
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
    Ok(CallToolResult::success(vec![ContentBlock::image(
        base64::encode(&bytes),
        "image/png",
    )]))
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
        "the image was not written to {} within 10 seconds",
        path.display()
    )))
}

fn camera(mut arguments: Value) -> Result<CallToolResult, brp::CallError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(result: &CallToolResult) -> Vec<&str> {
        let blocks = result.content.iter();
        blocks
            .map(|block| &*block.as_text().unwrap().text)
            .collect()
    }

    #[test]
    fn the_guide_tool_gives_the_first_guide_unless_asked_for_others() {
        let first = call("guide", json!({}));
        assert!(texts(&first)[0].contains("## The loop"));
        assert_eq!(first, call("guide", json!({ "pages": [] })));

        let pages = [
            "distill://skill/modelling/measuring",
            "distill://skill/recipes/products",
        ];
        let both = call("guide", json!({ "pages": pages }));
        assert_eq!(texts(&both).len(), 2);
        assert!(texts(&both)[1].contains("A body with parts fixed to it"));
    }

    #[test]
    fn a_page_that_is_not_there_does_not_lose_the_others() {
        let pages = ["distill://skill/nope", guides::FIRST_PAGE];
        let some = call("guide", json!({ "pages": pages }));
        assert_ne!(some.is_error, Some(true));
        assert!(texts(&some)[0].contains("There is no guide nope."));
        let none = call("guide", json!({ "pages": ["nope"] }));
        assert_eq!(none.is_error, Some(true));
    }
}
