//! The tools that agents are offered. Each one is a [`Job`](crate::job::Job) in a window, except
//! `guide`, which reads this server's own pages, and `windows`, which chooses the window to use.
//! Every command has a tool, described by its schema in `distill_protocol`. The app reads the same
//! types, so the tools always match the app. The app checks what it is sent and says what is wrong.

use std::{sync::Arc, time::Duration};

use distill_protocol::{
    CameraParams, CommandKind, Effect, Library, MeasureParams, RenderParams, StatusParams,
    ViewParams, command_schemas, schema,
};
use rmcp::{
    ErrorData,
    model::{
        CallToolResponse, CallToolResult, ContentBlock, CreateTaskResult, JsonObject, Tool,
        ToolAnnotations,
    },
};
use serde_json::{Map, Value, json};

use crate::{
    guides,
    job::{Called, Job, VIEWS, failed},
    local::{self, CallError, Session},
    reply::{error, text},
    resources,
    tasks::{AT_ONCE, Tasks},
    updates::Updates,
};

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

/// Calls the tool `name`, and returns its result. If the call fails, the result says why and is marked
/// as an error.
///
/// While the tool waits for the app, it says so with `updates`. If it takes longer than
/// [`AT_ONCE`], it becomes one of `tasks`, and that is returned. Without `tasks`, which not every
/// agent's program supports, this waits for as long as it takes.
pub fn call(
    library: &Library,
    session: &Session,
    name: &str,
    arguments: Value,
    updates: &mut Updates,
    tasks: Option<&Tasks>,
) -> Result<CallToolResponse, ErrorData> {
    let arguments = without_nulls(arguments);
    if name == "guide" {
        return Ok(guide(library, &arguments).into());
    }
    if name == local::TOOL {
        let listed = match serde_json::from_value(arguments) {
            Ok(params) => session
                .windows(params)
                .map_or_else(|failure| failed(&failure), text),
            Err(wrong) => error(wrong.to_string()),
        };
        return Ok(listed.into());
    }
    let limit = tasks.map(|_| AT_ONCE);
    Ok(
        match (in_a_window(session, name, arguments, updates, limit), tasks) {
            (Ok((job, Called::Waiting(why))), Some(tasks)) => {
                CallToolResponse::Task(CreateTaskResult::new(tasks.add(job, why)?))
            }
            // Without a limit, it has been waited for.
            (Ok((_, Called::Waiting(why))), None) => error(why).into(),
            (Ok((job, Called::Done(result))), _) => {
                job.clean_up();
                result.into()
            }
            (Err(failure), _) => failed(&failure).into(),
        },
    )
}

/// Calls a tool that uses a window, and waits for it for at most `limit`.
fn in_a_window(
    session: &Session,
    name: &str,
    arguments: Value,
    updates: &mut Updates,
    limit: Option<Duration>,
) -> Result<(Job, Called), CallError> {
    // Any other tool needs an object, which a new window would not have.
    let starts_an_object = name
        .parse()
        .is_ok_and(|kind: CommandKind| kind.effect() == Effect::ReplacesObject);
    let app = session.app(starts_an_object)?;
    let job = Job::start(&app, name, arguments)?;
    let called = job.result(&app, limit, |why| updates.waiting(why))?;
    Ok((job, called))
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
    use super::*;
    use crate::testing::{self, texts};

    /// Reads `pages` with the `guide` tool, with no window open and an empty library.
    fn guide(pages: Value) -> CallToolResult {
        super::guide(&testing::empty_library(), &pages)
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
