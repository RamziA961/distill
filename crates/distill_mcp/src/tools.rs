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
    reply::{OUTDATED, Reply},
    resources,
    updates::Updates,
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

/// The result of calling the tool `name`: its content, marked as an error if the call failed. While
/// it waits for the app, it says so with `updates`.
pub fn call(
    library: &Library,
    session: &Session,
    name: &str,
    arguments: Value,
    updates: &mut Updates,
) -> CallToolResult {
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
        .and_then(|app| Call { app, updates }.tool(name, arguments))
        .unwrap_or_else(|failure| error(failure.to_string()))
}

/// How long a tool waits for the pipeline to settle.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long to wait for a picture. It usually takes a few frames, but the app first waits for the
/// shaders that the picture needs, and some computers take long to compile them.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(60);

/// A tool that is being carried out in a window.
struct Call<'a> {
    app: App,
    /// Hears what the tool is waiting for.
    updates: &'a mut Updates,
}

impl Call<'_> {
    /// Calls the tool `name`, which is not `guide` or `windows`.
    fn tool(&mut self, name: &str, arguments: Value) -> Result<CallToolResult, CallError> {
        match name {
            "status" => self.status(arguments).map(CallToolResult::structured),
            "screenshot" => {
                let status = self.app.call(method::STATUS, json!({}))?;
                let image = self.image_of(method::SCREENSHOT, Map::new())?;
                Ok(noting_outdated(image, &status))
            }
            "render" => self.render(arguments),
            "view" => self.app.call(method::VIEW, arguments).map(text),
            "measure" => {
                let status = self.settled()?;
                let measured = self.app.call(method::MEASURE, arguments)?;
                Ok(noting_outdated(
                    CallToolResult::structured(measured),
                    &status,
                ))
            }
            "camera" => self.camera(arguments),
            _ => match name.parse() {
                Ok(kind) => self.command(kind, arguments),
                Err(_) => Ok(error(format!("There is no tool {name}."))),
            },
        }
    }

    fn status(&mut self, mut arguments: Value) -> Result<Value, CallError> {
        let wait = arguments
            .as_object_mut()
            .and_then(|fields| fields.remove("wait"))
            .is_some_and(|wait| wait == true);
        if wait {
            self.settled()?;
        }
        self.app.call(method::STATUS, arguments)
    }

    /// Waits for the pipeline to settle and returns the status. After [`SETTLE_TIMEOUT`], it
    /// returns the status as it is, with `settled` still false. It does not wait if no object is
    /// open.
    fn settled(&mut self) -> Result<Value, CallError> {
        let start = std::time::Instant::now();
        loop {
            let status = self.app.call(method::STATUS, json!({}))?;
            let pipeline = &status["pipeline"];
            if pipeline.is_null() || pipeline["settled"] == true || start.elapsed() > SETTLE_TIMEOUT
            {
                return Ok(status);
            }
            self.updates.waiting("Waiting for the steps to run");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Runs the command `kind`. The app only starts an export once the steps have run, so it
    /// includes every change made before it. A command that changes the object answers with a
    /// [`Reply`] once its change has run, so that the reply can include any errors.
    fn command(
        &mut self,
        kind: CommandKind,
        arguments: Value,
    ) -> Result<CallToolResult, CallError> {
        let mut command = match arguments {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        command.insert("command".into(), kind.name().into());
        let outcome = self
            .app
            .command(Value::Object(command), |why| self.updates.waiting(why))?;
        if matches!(kind.effect(), Effect::Saves | Effect::Exports) {
            return Ok(text(outcome));
        }
        let status = serde_json::from_value(self.settled()?)
            .map_err(|error| CallError::Broken(error.to_string()))?;
        let reply = json!(Reply::new(kind.effect(), outcome, status));
        Ok(text(reply))
    }

    fn render(&mut self, arguments: Value) -> Result<CallToolResult, CallError> {
        let mut params = match arguments {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        params.remove("path");
        let status = self.settled()?;
        let image = self.image_of(method::RENDER, params)?;
        Ok(noting_outdated(image, &status))
    }

    /// Calls `method` with `params` and a path chosen by this server, waits for the app to write
    /// the image there, and returns the image.
    fn image_of(
        &mut self,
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
        self.app.call(method, Value::Object(params))?;
        let bytes = self.wait_for(&path)?;
        _ = std::fs::remove_file(&path);
        Ok(CallToolResult::success(vec![ContentBlock::image(
            base64::encode(&bytes),
            "image/png",
        )]))
    }

    /// Waits for the app to write the file at `path`, and returns its contents.
    fn wait_for(&mut self, path: &PathBuf) -> Result<Vec<u8>, CallError> {
        let start = Instant::now();
        while start.elapsed() < PICTURE_TIMEOUT {
            if let Ok(bytes) = std::fs::read(path) {
                return Ok(bytes);
            }
            self.updates.waiting("Waiting for the picture");
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(CallError::Broken(format!(
            "the image was not written to {} within {} seconds",
            path.display(),
            PICTURE_TIMEOUT.as_secs()
        )))
    }

    fn camera(&mut self, mut arguments: Value) -> Result<CallToolResult, CallError> {
        if let Some(view) = arguments
            .as_object_mut()
            .and_then(|fields| fields.remove("view"))
        {
            let Some((_, action)) = VIEWS.iter().find(|(name, _)| view == *name) else {
                return Ok(error(format!("There is no view {view}.")));
            };
            self.app.call(method::ACTION, json!({ "action": action }))?;
            // Give the app time to turn the camera in its next frame.
            std::thread::sleep(Duration::from_millis(100));
        }
        self.app.call(method::CAMERA, arguments).map(text)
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

/// `value` as compact JSON text. A model reads it just as well without indentation, which would
/// double its length.
fn text(value: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())])
}

/// Adds to `result`, which shows or measures the model, that the model has not changed because a step
/// is broken, if `status` says so.
fn noting_outdated(mut result: CallToolResult, status: &Value) -> CallToolResult {
    if status["pipeline"]["outdated"] == true {
        result.content.push(ContentBlock::text(OUTDATED));
    }
    result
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

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use distill_local::{connection::Windows, settings::SettingsFile};
    use distill_protocol::{Answer, NOT_READY, Refusal, Request};

    use super::*;

    /// Opens a window that is not ready for the first command. An export in it takes a little
    /// longer than the time between two updates.
    fn open_exporting(windows: &Windows) {
        let window = windows.listen(1.into()).unwrap();
        std::thread::spawn(move || {
            let mut started = Instant::now();
            let mut ready = false;
            while let Ok(mut client) = window.accept() {
                while let Ok(Some(request)) = client.receive::<Request>() {
                    if request.method == method::COMMAND && !std::mem::replace(&mut ready, true) {
                        _ = client.send(&Answer::Error(Refusal {
                            code: NOT_READY,
                            message: "Another export is under way.".into(),
                        }));
                        continue;
                    }
                    let answer = match &*request.method {
                        method::COMMAND => {
                            started = Instant::now();
                            json!({ "export": 7 })
                        }
                        method::EXPORT => {
                            assert_eq!(request.params, Some(json!({ "export": 7 })));
                            match started.elapsed() > Duration::from_millis(1200) {
                                true => json!({ "dir": "/out", "files": ["/out/cow.stl"] }),
                                false => Value::Null,
                            }
                        }
                        _ => json!({}),
                    };
                    _ = client.send(&Answer::Result(answer));
                }
            }
        });
    }

    /// The session of an agent, with only such a window. Its folder is named after `test`.
    fn exporting(test: &str) -> Session {
        let folder = format!("distill-tools-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        let windows = Windows::in_folder(folder.clone());
        open_exporting(&windows);
        let settings = SettingsFile::at(folder.join("settings.json"));
        Session::new(windows, settings, "/nowhere/distill".into())
    }

    #[test]
    fn a_call_from_the_shell_waits_for_the_export_that_it_starts() {
        let app = exporting("shell").app(false).unwrap();
        let export = json!({ "command": "export_mesh" });
        let written = crate::answer(&app, method::COMMAND, export).unwrap();
        assert_eq!(written["files"], json!(["/out/cow.stl"]));
        // Any other answer is passed on as it is.
        assert_eq!(
            crate::answer(&app, method::STATUS, json!({})).unwrap(),
            json!({})
        );
    }

    #[test]
    fn an_export_is_waited_for_and_the_agent_hears_of_it() {
        let session = exporting("tool");
        let library = Library {
            modules: Vec::new(),
            steps: Vec::new(),
        };
        let (sender, sent) = mpsc::channel();
        let mut updates = Updates::new(move |seconds, what| {
            sender.send((seconds, what.to_string())).unwrap();
        });
        let result = call(&library, &session, "export_mesh", json!({}), &mut updates);
        assert!(texts(&result)[0].contains("/out/cow.stl"), "{result:?}");
        let sent: Vec<_> = sent.try_iter().collect();
        assert!(
            matches!(&*sent, [(1.0.., what)] if what == "Exporting"),
            "{sent:?}"
        );
    }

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
    fn what_shows_an_outdated_model_says_so() {
        let noted = |outdated: bool| {
            let status = json!({ "pipeline": { "outdated": outdated } });
            noting_outdated(text(json!("measured")), &status)
        };
        assert_eq!(texts(&noted(false)).len(), 1);
        assert_eq!(texts(&noted(true))[1], OUTDATED);
        // Nothing is open.
        let nothing = noting_outdated(text(json!("measured")), &json!({ "pipeline": null }));
        assert_eq!(texts(&nothing).len(), 1);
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
