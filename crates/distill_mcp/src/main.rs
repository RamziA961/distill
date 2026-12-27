//! An MCP server for distill. It lets an MCP client, such as Claude Code or Claude Desktop,
//! control the running app.
//!
//! The server holds no state and does no work itself. Every tool except `guide` is a call to the
//! app's control server, described by the types in `distill_protocol`. No tool can do anything
//! that the app cannot.
//!
//! `distill-mcp call <method> [params]` calls a method of the control server instead, and prints
//! its result. `scripts/call` uses this.
//!
//! `rmcp` serves MCP over stdio. Calls to the app block, so each tool runs on one of tokio's
//! blocking threads, and the server can keep answering in the meantime.

use std::process::ExitCode;

use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, Implementation, ListResourcesResult,
        ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    transport::stdio,
};
use serde_json::Value;

use crate::app::App;

mod app;
mod base64;
#[cfg(test)]
mod evals;
mod guides;
mod reply;
mod resources;
mod tools;

/// What the client is told about distill when it connects. It is written for the model that uses
/// the tools.
const INSTRUCTIONS: &str = "\
distill turns a mesh into a signed distance field (SDF), runs a pipeline of shader steps \
over it in order, and shows the result; it exports the result as a \
mesh or as PNG slices, for any kind of 3D printer or other use. One object is open at a time: a mesh and its \
pipeline, saved together as a .distill file. `new` starts one with no mesh, whose \
steps add shapes.

Each step is a WESL script with `fn sdf(p: vec3<f32>, d: f32) -> f32`, run at each point \
`p` of the model in model units, given the distance `d` the steps before left there, \
returning the new distance (negative inside). Its parameters are `override` declarations \
such as `override amount: f32 = 0.1;`, whose numbers set_value changes in the script. A step \
can instead be built in, for what no script can do: `true_distances` makes `d` a distance \
again after a step that bent it, before one that hollows or offsets, and \
`remove_crumbs` removes crumbs and stray parts that touch nothing else.

Before modelling, read distill://skill/modelling, with the `guide` tool: the coordinates, and how to plan, build and \
check a model. It lists further guides and recipes with when to read each: read those the \
task calls for, not all.

For a common job, add a step that comes ready made, with `add_step` and its name as \
`ready_made`: distill://library/steps lists them, such as `hollow`, `drain_hole`, and shapes to add or cut away. \
Its values start at ones that suit the model's size.

Before writing a script, read the library's pages, the same way: distill://library/script shows a \
whole script and the rules a field follows; distill://library/sdf holds shapes and ways to \
combine, hollow and cut them; distill://library/space turns, places, mirrors, repeats, twists and \
bends shapes or the model itself; distill://library/noise roughens; distill://library/pattern textures a surface, as knurls, \
scales or leather do; distill://library/lattice fills a model with rods or thin walls, or makes a web of its surface. Each says how to call \
it. Import and reuse them rather than writing your own.

Build the pipeline from small steps, one job each, named for it (\"flat base\", \"hollow\", \
\"drain hole\"), rather than one script doing everything: each can then be previewed, \
switched off, moved and tuned on its own. Each step reads the field the step before left, \
so their order is the order things happen in.

Work in a loop: read `status`, change the object with a command tool (`add_step`, \
`set_script`, `set_value`, `open` and the rest), and look with `render`; turn a section on \
with `view` to see inside, such as a shell's wall. A command that changes the object \
answers once its change has run, briefly: its outcome, `settled`, `steepness`, and whatever \
is wrong, such as a failing step or a face the result is cut off at, which are left out when \
all is well. `status` gives everything, each step's parameters included. Exports wait for \
every change before them. Steps are counted from 0. `undo` takes back the last change to \
the steps, `redo` puts it back.

Sizes are in model units, the mesh's own: read the model's bounds and the grid's voxel size \
in `status` before choosing distances such as a wall's thickness. Details thinner than \
about two voxels are lost.";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some((first, call)) = arguments.split_first() {
        return match (first.as_str(), call) {
            ("call", [method]) => print_call(method, "{}"),
            ("call", [method, params]) => print_call(method, params),
            _ => {
                eprintln!("Usage: distill-mcp [call <method> [params as JSON]]");
                ExitCode::from(2)
            }
        };
    }
    let server = match Distill.serve(stdio()).await {
        Ok(server) => server,
        Err(error) => {
            eprintln!("distill-mcp could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    match server.waiting().await {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("distill-mcp stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Calls `method` with `params`, which is JSON, and prints its result as JSON.
fn print_call(method: &str, params: &str) -> ExitCode {
    let result = serde_json::from_str(params)
        .map_err(|error| format!("The parameters are not JSON: {error}"))
        .and_then(|params| {
            App::find()
                .and_then(|app| app.call(method, params))
                .map_err(|error| error.to_string())
        });
    match result {
        Ok(result) => {
            println!("{result:#}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// The server. It holds nothing, because every tool asks the app.
struct Distill;

impl ServerHandler for Distill {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("distill", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools::list()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.into_owned();
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        tokio::task::spawn_blocking(move || tools::call(&name, arguments))
            .await
            .map(Into::into)
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        match tokio::task::spawn_blocking(resources::list).await {
            Ok(resources) => Ok(ListResourcesResult::with_all_items(resources)),
            Err(error) => Err(ErrorData::internal_error(error.to_string(), None)),
        }
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let uri = request.uri.clone();
        match tokio::task::spawn_blocking(move || resources::read(&uri)).await {
            Ok(Ok(contents)) => Ok(ReadResourceResult::new(vec![contents]).into()),
            Ok(Err(message)) => Err(ErrorData::resource_not_found(message, None)),
            Err(error) => Err(ErrorData::internal_error(error.to_string(), None)),
        }
    }
}
