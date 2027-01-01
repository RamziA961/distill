//! Lets an agent use distill. This is an MCP server, which any program that supports MCP can start,
//! by running `distill mcp`.
//!
//! MCP, the Model Context Protocol, is a standard way to give agents tools. The agent's program
//! starts this server and talks to it over stdin and stdout. The server passes each call on to a
//! window of the app:
//!
//! ```text
//! agent  <-- MCP -->  this server  <-- distill_protocol -->  window
//! ```
//!
//! - **Tools** let the agent change the object and look at it. The server does none of this work
//!   itself. All tools but `guide` and `windows` are calls to the app, so an agent can only do what
//!   the app can.
//! - **Guides** teach the agent how to model, and the library's pages tell it what scripts can use.
//!
//! The server remembers which window the agent uses. If none is open when the agent starts an
//! object, it opens one.
//!
//! [`call`] does without MCP: it calls the app once and prints the answer. This is `distill call`.

use std::{ops::ControlFlow, process::ExitCode, sync::Arc};

use distill_local::{
    connection::{WindowId, Windows},
    settings::SettingsFile,
};
use distill_protocol::{Library, Progress, WaitForSteps, method};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CancelTaskParams, GetTaskParams, GetTaskResult,
        Implementation, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
        ProgressNotificationParam, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, ServerCapabilities, ServerConfig, UpdateTaskParams,
    },
    service::RequestContext,
    transport::stdio,
};
use serde_json::Value;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::Notify,
};

use crate::{
    local::{App, CallError, Session},
    tasks::Tasks,
    updates::Updates,
    watched::Watched,
};

mod base64;
#[cfg(test)]
mod evals;
mod guides;
mod job;
mod local;
mod reply;
mod resources;
// Without a store, a server has no tasks, and some of this is not used.
#[cfg_attr(not(feature = "local"), expect(dead_code))]
mod tasks;
#[cfg(test)]
#[cfg_attr(not(feature = "local"), expect(dead_code))]
mod testing;
mod tools;
mod updates;
mod watched;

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
it. Import and reuse them rather than writing your own. Sizes and functions that several steps need go \
in a module of the object: see distill://skill/modelling/modules.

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
every change before them. An export that is still running when your program closes is \
cancelled. Steps are counted from 0. `undo` takes back the last change to \
the steps, `redo` puts it back.

Sizes are in model units, the mesh's own: read the model's bounds and the grid's voxel size \
in `status` before choosing distances such as a wall's thickness. Details thinner than \
about two voxels are lost. For a length the user gives in a real unit, such as a wall of 2 mm, \
set the model's size first (`set_size`), then give `set_value` its `unit`, or put `@unit(mm)` \
before a parameter of your own.";

/// Serves one agent over stdin and stdout until it leaves. `library` is what scripts can import,
/// which the agent can read about.
pub fn serve(library: Library) -> ExitCode {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("The MCP server could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (input, output) = stdio();
    let served = Distill::of_user(library)
        .and_then(|server| runtime.block_on(serve_until_left(server, input, output)));
    // A tool may still be waiting for the app, which nobody needs any more.
    runtime.shutdown_background();
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// Serves the agent's program over `input` and `output` until it disconnects. Work that is still
/// unfinished then is cancelled, because nobody is left to use the result.
// Calls to the app block, so each tool runs on one of tokio's blocking threads. The server can then
// keep answering in the meantime.
async fn serve_until_left(
    server: Distill,
    input: impl AsyncRead + Send + Unpin + 'static,
    output: impl AsyncWrite + Send + Unpin + 'static,
) -> Result<(), String> {
    let session = server.session.clone();
    let cancel_all = move || {
        let session = session.clone();
        blocking(move || session.cancel_all())
    };
    let left = Arc::new(Notify::new());
    let input = Watched::new(input, left.clone());
    let server = (server.serve((input, output)).await)
        .map_err(|error| format!("The MCP server could not start: {error}"))?;
    let at_once = tokio::spawn({
        let (left, cancel_all) = (left.clone(), cancel_all.clone());
        async move {
            left.notified().await;
            cancel_all().await
        }
    });
    let ended = server.waiting().await;
    // The process exits soon after this function returns, so wait until the cancelling is done. If the
    // server stopped for another reason, `left` was never notified, and this does it.
    left.notify_one();
    _ = at_once.await;
    // Calls that were still running may have started more work since then.
    _ = cancel_all().await;
    ended
        .map(|_| ())
        .map_err(|error| format!("The MCP server stopped: {error}"))
}

/// Where this server keeps its tasks, if it can. Without this, it offers none, and every call waits
/// until it is done.
fn tasks() -> Option<Arc<Tasks>> {
    #[cfg(feature = "local")]
    return Some(Tasks::new(tasks::MemoryStore::default()).into());
    #[cfg(not(feature = "local"))]
    None
}

/// Calls `method` once and prints the answer as JSON. The methods are in
/// `distill_protocol::method`, and `params` has their parameters as JSON.
///
/// This calls `window`, or without one, the only window that is open.
pub fn call(window: Option<WindowId>, method: &str, params: &str) -> ExitCode {
    let result = serde_json::from_str(params)
        .map_err(|error| format!("The parameters are not JSON: {error}"))
        .and_then(|params| {
            App::find(window)
                .and_then(|app| answer(&app, method, params))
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

/// Calls `method` in `app` and returns its answer. For a command, this is the final outcome, as a
/// shell has nothing to do with an export that has only started.
fn answer(app: &App, method: &str, params: Value) -> Result<Value, CallError> {
    match method {
        method::COMMAND => {
            let work = app.start(method, params, WaitForSteps::No)?;
            match app.wait(work, None, |_| ControlFlow::Continue(()))? {
                Progress::Done(finished) => Ok(finished.answer),
                Progress::Waiting(why) => Err(CallError::Broken(why)),
            }
        }
        _ => app.call(method, params),
    }
}

/// Connects the call in `context` with the tool that answers it. The tool can report its progress to
/// the agent's program, if that has asked for it by sending a token. It can also find out whether the
/// program has cancelled the call.
fn updates(context: RequestContext<RoleServer>) -> Updates {
    let token = context.meta.get_progress_token();
    let runtime = tokio::runtime::Handle::current();
    let cancelled = context.ct.clone();
    let send = move |seconds, waiting_for: &str| {
        if let Some(token) = &token {
            let progress = ProgressNotificationParam::new(token.clone(), seconds)
                .with_message(waiting_for.to_string());
            // The tool goes on even if nobody hears of it.
            _ = runtime.block_on(context.peer.notify_progress(progress));
        }
    };
    Updates::new(send, move || cancelled.is_cancelled())
}

/// The server, with what it knows of its agent.
struct Distill {
    library: Arc<Library>,
    session: Arc<Session>,
    /// The tasks, if the server offers them.
    tasks: Option<Arc<Tasks>>,
}

impl Distill {
    /// Creates a server that uses this user's windows and settings.
    fn of_user(library: Library) -> Result<Self, String> {
        let windows = Windows::users()
            .ok_or("There is no folder in which to find the windows of distill.")?;
        let settings = SettingsFile::users()
            .ok_or("There is no folder in which to find the settings of distill.")?;
        // Found now, because the program may be replaced by a newer one while this runs.
        let program = std::env::current_exe()
            .map_err(|error| format!("The program of distill was not found: {error}"))?;
        Ok(Self {
            library: library.into(),
            session: Session::new(windows, settings, program).into(),
            tasks: tasks(),
        })
    }

    /// The tasks. Only used once rmcp has checked that the server offers them.
    fn tasks(&self) -> Result<Arc<Tasks>, ErrorData> {
        let none = || ErrorData::invalid_params("This server keeps no tasks.", None);
        self.tasks.clone().ok_or_else(none)
    }
}

/// Runs `work`, which blocks, on a thread where that is fine.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ErrorData> {
    (tokio::task::spawn_blocking(work).await)
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
}

impl ServerHandler for Distill {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources();
        let capabilities = match self.tasks {
            Some(_) => capabilities.enable_tasks().build(),
            None => capabilities.build(),
        };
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
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let (library, session) = (self.library.clone(), self.session.clone());
        let knows_tasks = context
            .client_capabilities()
            .is_some_and(|client| client.supports_tasks());
        let tasks = self.tasks.clone().filter(|_| knows_tasks);
        let name = request.name.into_owned();
        let mut updates = updates(context);
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        blocking(move || {
            let tasks = tasks.as_deref();
            tools::call(&library, &session, &name, arguments, &mut updates, tasks)
        })
        .await?
    }

    async fn get_task(
        &self,
        request: GetTaskParams,
        _: RequestContext<RoleServer>,
    ) -> Result<GetTaskResult, ErrorData> {
        let (tasks, session) = (self.tasks()?, self.session.clone());
        let task = blocking(move || tasks.get(&session, &request.task_id)).await??;
        Ok(GetTaskResult::new(task))
    }

    /// Takes the user's answers to what a task has asked. distill's tasks never ask anything.
    async fn update_task(
        &self,
        request: UpdateTaskParams,
        _: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        let tasks = self.tasks()?;
        blocking(move || tasks.check(&request.task_id)).await?
    }

    async fn cancel_task(
        &self,
        request: CancelTaskParams,
        _: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        let tasks = self.tasks()?;
        let session = self.session.clone();
        blocking(move || tasks.cancel(&session, &request.task_id)).await?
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
