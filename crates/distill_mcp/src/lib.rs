//! An MCP server for distill. It lets an agent, in any MCP client, control the app. The app runs
//! it as `distill mcp`.
//!
//! The server does no work itself. Every tool except `guide` and `windows` is a call to the
//! control server of one of the app's windows, described by the types in `distill_protocol`. No
//! tool can do anything that the app cannot. The server only remembers which window the agent
//! uses, and opens one when the agent starts an object and there is none.
//!
//! [`call`] calls a method of the control server instead, and prints its result. The app runs it
//! as `distill call`.
//!
//! `rmcp` serves MCP over stdio. Calls to the app block, so each tool runs on one of tokio's
//! blocking threads, and the server can keep answering in the meantime.

use std::{process::ExitCode, sync::Arc};

use distill_local::{
    connection::{WindowId, Windows},
    settings::SettingsFile,
};
use distill_protocol::Library;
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

use crate::local::{App, Session};

mod base64;
#[cfg(test)]
mod evals;
mod guides;
mod local;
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

distill does not have to be open: `new`, `open` and `import` open a window if there is none, \
and it stays open for the user when you are done. If one window is open, the tools use it, with \
whatever the user has open there. `windows` lists the open windows, chooses between them, and opens another, which \
leaves the user's object alone.

Keep to one window where you can. For the next object, save the one you have and use `new` or `open` \
in the same window. Open another only to work on two objects at once, or to leave alone \
what the user has open. You cannot close windows, and the user limits how many can be open.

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
is wrong, such as a failing step, or `warnings` that name the guide to read, which are left out when \
all is well. `status` gives everything, each step's parameters included. Exports wait for \
every change before them. Steps are counted from 0. `undo` takes back the last change to \
the steps, `redo` puts it back.

Sizes are in model units, the mesh's own: read the model's bounds and the grid's voxel size \
in `status` before choosing distances such as a wall's thickness. Details thinner than \
about two voxels are lost. For a length the user gives in a real unit, such as a wall of 2 mm, \
set the model's size first (`set_size`), then give `set_value` its `unit`, or put `@unit(mm)` \
before a parameter of your own.";

/// Serves one agent over stdin and stdout until it leaves. `library` is what scripts can import,
/// which the agent can read about.
#[tokio::main(flavor = "current_thread")]
pub async fn serve(library: Library) -> ExitCode {
    let Some(windows) = Windows::users() else {
        eprintln!("There is no folder in which to find the windows of distill.");
        return ExitCode::FAILURE;
    };
    let Some(settings) = SettingsFile::users() else {
        eprintln!("There is no folder in which to find the settings of distill.");
        return ExitCode::FAILURE;
    };
    // Found now, because the program may be replaced by a newer one while this runs.
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => {
            eprintln!("The program of distill was not found: {error}");
            return ExitCode::FAILURE;
        }
    };
    let session = Session::new(windows, settings, program);
    let server = match (Distill {
        library: library.into(),
        session: session.into(),
    })
    .serve(stdio())
    .await
    {
        Ok(server) => server,
        Err(error) => {
            eprintln!("The MCP server could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    match server.waiting().await {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("The MCP server stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Calls `method` of `window`, or of the only one that is open, with `params`, which is JSON, and
/// prints its result as JSON.
pub fn call(window: Option<WindowId>, method: &str, params: &str) -> ExitCode {
    let result = serde_json::from_str(params)
        .map_err(|error| format!("The parameters are not JSON: {error}"))
        .and_then(|params| {
            App::find(window)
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

/// The server, with what it knows of its agent.
struct Distill {
    library: Arc<Library>,
    session: Arc<Session>,
}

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
        let (library, session) = (self.library.clone(), self.session.clone());
        let name = request.name.into_owned();
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        tokio::task::spawn_blocking(move || tools::call(&library, &session, &name, arguments))
            .await
            .map(Into::into)
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let resources = resources::list(&self.library);
        Ok(ListResourcesResult::with_all_items(resources))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        match resources::read(&self.library, &request.uri) {
            Ok(contents) => Ok(ReadResourceResult::new(vec![contents]).into()),
            Err(message) => Err(ErrorData::resource_not_found(message, None)),
        }
    }
}
