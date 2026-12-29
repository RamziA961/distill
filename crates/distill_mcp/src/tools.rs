//! The tools. Each one makes one or two calls to the app's control server, except `guide`, which
//! reads this server's own pages, and `windows`, which chooses the window to call. Every command
//! has a tool, described by its schema in `distill_protocol`. The app reads the same types, so
//! the tools always match the app. The app checks what it is sent and says what is wrong.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use distill_local::folders;
use distill_protocol::{
    CameraParams, CommandKind, Effect, Library, MeasureParams, RenderParams, StatusParams,
    ViewParams, command_schemas, method, schema,
};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};
use serde_json::{Map, Value, json};

use crate::{
    base64, guides,
    local::{self, App, CallError, Session},
    reply::Reply,
    resources,
};

/// The fixed views that the camera tool can turn to, and the keymap action for each.
const VIEWS: [(&str, &str); 4] = [
    ("front", "ViewFront"),
    ("side", "ViewSide"),
    ("top", "ViewTop"),
    ("frame_all", "FrameAll"),
];

/// Every tool that agents are offered, each with its description and what it takes.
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
        local::tool(),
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
    // Every command has a tool.
    tools.extend(command_schemas().into_iter().map(|command| {
        Tool::new(
            command.kind.name(),
            command.description,
            object(command.fields),
        )
    }));
    tools
}

/// Turns a schema into the object that a tool holds. A schema is always an object.
pub fn object(schema: Value) -> Arc<JsonObject> {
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

/// The parameters of the status, with an added one for waiting.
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

/// The parameters of the camera, with an added one for the fixed views.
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

/// The result of calling the tool `name`: its content, marked as an error if the call failed.
pub fn call(library: &Library, session: &Session, name: &str, arguments: Value) -> CallToolResult {
    let arguments = without_nulls(arguments);
    if name == "guide" {
        return guide(library, &arguments);
    }
    if name == local::TOOL {
        return match serde_json::from_value(arguments) {
            Ok(params) => session
                .windows(params)
                .map_or_else(|failure| error(failure.to_string()), text),
            Err(wrong) => error(wrong.to_string()),
        };
    }
    // Any other tool needs an object, which a new window would not have.
    let starts_an_object = name
        .parse()
        .is_ok_and(|kind: CommandKind| kind.effect() == Effect::ReplacesObject);
    // Everything that the tool does is done in this one window.
    session
        .app(starts_an_object)
        .and_then(|app| call_in(&app, name, arguments))
        .unwrap_or_else(|failure| error(failure.to_string()))
}

/// Calls the tool `name`, which is not `guide` or `windows`, in the window `app`.
fn call_in(app: &App, name: &str, arguments: Value) -> Result<CallToolResult, CallError> {
    match name {
        "status" => status(app, arguments).map(CallToolResult::structured),
        "screenshot" => image_of(app, method::SCREENSHOT, Map::new()),
        "render" => render(app, arguments),
        "view" => app.call(method::VIEW, arguments).map(text),
        "measure" => settled(app)
            .and_then(|_| app.call(method::MEASURE, arguments))
            .map(CallToolResult::structured),
        "camera" => camera(app, arguments),
        _ => match name.parse() {
            Ok(kind) => command(app, kind, arguments),
            Err(_) => Ok(error(format!("There is no tool {name}."))),
        },
    }
}

/// The pages asked for, each under its address. A page that cannot be read is replaced by the
/// reason. The result is an error only if none of them can be read.
fn guide(library: &Library, arguments: &Value) -> CallToolResult {
    let asked: Vec<&str> = match &arguments["pages"] {
        Value::Array(pages) => pages.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let asked = match asked.is_empty() {
        true => vec![guides::FIRST_PAGE],
        false => asked,
    };
    let pages: Vec<_> = asked
        .iter()
        .map(|uri| resources::page(library, uri))
        .collect();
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

fn status(app: &App, mut arguments: Value) -> Result<Value, CallError> {
    let wait = arguments
        .as_object_mut()
        .and_then(|fields| fields.remove("wait"))
        .is_some_and(|wait| wait == true);
    if wait {
        settled(app)?;
    }
    app.call(method::STATUS, arguments)
}

/// Waits for the pipeline to settle and returns the status. After [`SETTLE_TIMEOUT`], it returns
/// the status as it is, with `settled` still false. It does not wait if no object is open.
fn settled(app: &App) -> Result<Value, CallError> {
    let start = std::time::Instant::now();
    loop {
        let status = app.call(method::STATUS, json!({}))?;
        let pipeline = &status["pipeline"];
        if pipeline.is_null() || pipeline["settled"] == true || start.elapsed() > SETTLE_TIMEOUT {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Runs the command `kind`. An export first waits for the pipeline to settle, so that it
/// includes every change made before it. A command that changes the object answers with a
/// [`Reply`] once its change has run, so that the reply can include any errors.
fn command(app: &App, kind: CommandKind, arguments: Value) -> Result<CallToolResult, CallError> {
    let mut command = match arguments {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    command.insert("command".into(), kind.name().into());
    if kind.effect() == Effect::Exports {
        settled(app)?;
    }
    let outcome = when_ready(app, &Value::Object(command))?;
    if matches!(kind.effect(), Effect::Saves | Effect::Exports) {
        return Ok(text(outcome));
    }
    let status = serde_json::from_value(settled(app)?)
        .map_err(|error| CallError::Broken(error.to_string()))?;
    let reply = json!(Reply::new(kind.effect(), outcome, status));
    Ok(text(reply))
}

/// Sends `command`. If the app is not ready for it, tries again for up to [`SETTLE_TIMEOUT`].
fn when_ready(app: &App, command: &Value) -> Result<Value, CallError> {
    let start = std::time::Instant::now();
    loop {
        match app.call(method::COMMAND, command.clone()) {
            Err(CallError::NotReady(_)) if start.elapsed() < SETTLE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            answer => return answer,
        }
    }
}

/// `value` as compact JSON text. A model reads it just as well without indentation, which would
/// double its length.
fn text(value: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())])
}

fn error(message: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

/// `arguments` without the fields set to null. Some clients send null for a field that is left
/// out, and the app refuses it.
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

/// The parameters of a render, without its path, as the tool answers with the image itself.
fn render_schema() -> Value {
    let mut schema = schema::<RenderParams>();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove("path");
    }
    schema
}

fn render(app: &App, arguments: Value) -> Result<CallToolResult, CallError> {
    let mut params = match arguments {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    params.remove("path");
    settled(app)?;
    image_of(app, method::RENDER, params)
}

/// Calls `method` with `params` and a path chosen by this server, waits for the app to write the
/// image there, and returns the image.
fn image_of(
    app: &App,
    method: &str,
    mut params: Map<String, Value>,
) -> Result<CallToolResult, CallError> {
    let path = folders::temporary(format!(
        "distill-mcp-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos())
    ));
    params.insert("path".into(), json!(path));
    app.call(method, Value::Object(params))?;
    let bytes = wait_for(&path)?;
    _ = std::fs::remove_file(&path);
    Ok(CallToolResult::success(vec![ContentBlock::image(
        base64::encode(&bytes),
        "image/png",
    )]))
}

/// How long to wait for a picture. It usually takes a few frames, but the app first waits for the
/// shaders that the picture needs, and some computers take long to compile them.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(60);

/// Waits for the app to write the file at `path`, and returns its contents.
fn wait_for(path: &PathBuf) -> Result<Vec<u8>, CallError> {
    let start = Instant::now();
    while start.elapsed() < PICTURE_TIMEOUT {
        if let Ok(bytes) = std::fs::read(path) {
            return Ok(bytes);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(CallError::Broken(format!(
        "the image was not written to {} within {} seconds",
        path.display(),
        PICTURE_TIMEOUT.as_secs()
    )))
}

fn camera(app: &App, mut arguments: Value) -> Result<CallToolResult, CallError> {
    if let Some(view) = arguments
        .as_object_mut()
        .and_then(|fields| fields.remove("view"))
    {
        let Some((_, action)) = VIEWS.iter().find(|(name, _)| view == *name) else {
            return Ok(error(format!("There is no view {view}.")));
        };
        app.call(method::ACTION, json!({ "action": action }))?;
        // Give the app time to turn the camera in its next frame.
        std::thread::sleep(Duration::from_millis(100));
    }
    app.call(method::CAMERA, arguments).map(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads `pages` with the `guide` tool, with no window open and an empty library.
    fn guide(pages: Value) -> CallToolResult {
        let library = Library {
            modules: Vec::new(),
            steps: Vec::new(),
        };
        super::guide(&library, &pages)
    }

    fn texts(result: &CallToolResult) -> Vec<&str> {
        let blocks = result.content.iter();
        blocks
            .map(|block| &*block.as_text().unwrap().text)
            .collect()
    }

    #[test]
    fn the_guide_tool_gives_the_first_guide_unless_asked_for_others() {
        let first = guide(json!({}));
        assert!(texts(&first)[0].contains("## The loop"));
        assert_eq!(first, guide(json!({ "pages": [] })));

        let pages = [
            "distill://skill/modelling/measuring",
            "distill://skill/recipes/products",
        ];
        let both = guide(json!({ "pages": pages }));
        assert_eq!(texts(&both).len(), 2);
        assert!(texts(&both)[1].contains("A body with parts fixed to it"));
    }

    #[test]
    fn a_page_that_is_not_there_does_not_lose_the_others() {
        let pages = ["distill://skill/nope", guides::FIRST_PAGE];
        let some = guide(json!({ "pages": pages }));
        assert_ne!(some.is_error, Some(true));
        assert!(texts(&some)[0].contains("There is no guide nope."));
        let none = guide(json!({ "pages": ["nope"] }));
        assert_eq!(none.is_error, Some(true));
    }
}
