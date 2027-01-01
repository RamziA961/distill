//! Tasks: tool calls that an agent's program does not have to wait for.
//!
//! If a tool is not done soon, a program that supports MCP's Tasks gets the id of a task instead of a
//! result. The program then asks now and then how the task is doing, and can cancel it. The agent is
//! free to do something else in the meantime.
//!
//! The window does the work, whether or not anyone asks. A task only remembers which work to ask the
//! window about, so it is plain data, and a [`TaskStore`] decides where it is kept.

use std::{io, ops::ControlFlow, time::Duration};

use rmcp::{
    ErrorData,
    model::{CallToolResult, DetailedTask, Task, TaskPayload, TaskStatus},
    task_manager::current_timestamp,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    job::{Called, Job, failed},
    local::{CallError, Session},
};

#[cfg(feature = "local")]
mod memory;
#[cfg(feature = "local")]
pub use memory::MemoryStore;
#[cfg(all(test, feature = "local"))]
mod tests;

/// How long a tool can take before it becomes a task. Most are done sooner, and the agent then has
/// the result at once.
pub const AT_ONCE: Duration = Duration::from_secs(5);

/// How often an agent's program should ask how a task is doing.
const ASK_EVERY: Duration = Duration::from_secs(1);

/// How long to wait for cancelled work to stop. Most work stops sooner, so the task has usually ended
/// by the time the agent's program asks about it again.
const STOPS_WITHIN: Duration = Duration::from_secs(1);

/// How long a task is kept. This is long enough for exports that take hours.
const KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// A task as it is kept in a [`TaskStore`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTask {
    /// What the agent's program is told about it. This includes the result once there is one.
    pub shown: DetailedTask,
    job: Job,
}

impl SavedTask {
    /// The id that the agent's program asks with.
    pub fn id(&self) -> &str {
        &self.shown.task.task_id
    }

    /// Whether the task has a result or was cancelled. It then never changes again.
    pub fn has_ended(&self) -> bool {
        self.shown.status() != TaskStatus::Working
    }

    /// The same task, which has now ended with `payload`.
    fn ended(self, payload: TaskPayload) -> Self {
        let mut task = self.shown.task;
        task.last_updated_at = current_timestamp();
        task.status_message = None;
        Self {
            shown: DetailedTask::new(task, payload),
            ..self
        }
    }
}

/// Where tasks are kept. Each has a time to live, and can be forgotten after that.
pub trait TaskStore: Send + Sync {
    /// Saves a task under its id, in place of an earlier version. If that one has ended, this does
    /// nothing. Two questions about a task can be answered at the same time, and the later answer
    /// must not bring back a task that was cancelled.
    fn save(&self, task: SavedTask) -> io::Result<()>;

    /// The task with this id, if there is one.
    fn get(&self, id: &str) -> io::Result<Option<SavedTask>>;
}

/// The tasks of a server.
pub struct Tasks(Box<dyn TaskStore>);

impl Tasks {
    /// Keeps the tasks in `store`.
    pub fn new(store: impl TaskStore + 'static) -> Self {
        Self(Box::new(store))
    }

    /// Makes a task of `job`, which waits for what `why` says.
    pub fn add(&self, job: Job, why: String) -> Result<Task, ErrorData> {
        let now = current_timestamp();
        let id = uuid::Uuid::new_v4().to_string();
        let task = Task::new(id, TaskStatus::Working, now.clone(), now)
            .with_status_message(why)
            .with_ttl_ms(KEPT.as_millis() as u64)
            .with_poll_interval_ms(ASK_EVERY.as_millis() as u64);
        self.save(SavedTask {
            shown: DetailedTask::new(task.clone(), TaskPayload::Working),
            job,
        })?;
        Ok(task)
    }

    /// Says how the task `id` is doing. Its window is found through `session`.
    pub fn get(&self, session: &Session, id: &str) -> Result<DetailedTask, ErrorData> {
        self.ask(session, self.saved(id)?, Duration::ZERO)
    }

    /// Cancels the task `id` and its work. If the work was finished before it could be stopped, the
    /// task ends with its result as usual.
    pub fn cancel(&self, session: &Session, id: &str) -> Result<(), ErrorData> {
        let task = self.saved(id)?;
        if task.has_ended() {
            return Ok(());
        }
        let app = session.window(task.job.window());
        if let Err(failure) = task.job.cancel(&app)
            && app.is_open()
        {
            return Err(ErrorData::internal_error(failure.to_string(), None));
        }
        self.ask(session, task, STOPS_WITHIN).map(|_| ())
    }

    /// Asks the window how far `task` has got, and waits for at most `limit` for it to end.
    fn ask(
        &self,
        session: &Session,
        task: SavedTask,
        limit: Duration,
    ) -> Result<DetailedTask, ErrorData> {
        if task.has_ended() {
            return Ok(task.shown);
        }
        let app = session.window(task.job.window());
        // This is not saved, as the next question asks the window again.
        let waiting = |mut shown: DetailedTask, why| {
            shown.task.status_message = Some(why);
            Ok(shown)
        };
        let result = (task.job).result(&app, Some(limit), |_| ControlFlow::Continue(()));
        let payload = match result {
            Ok(Called::Waiting(why)) => return waiting(task.shown, why),
            // The window may still be doing the work, and answer the next time it is asked.
            Err(CallError::Broken(why)) if app.is_open() => return waiting(task.shown, why),
            Err(CallError::Cancelled(_)) => TaskPayload::Cancelled,
            Ok(Called::Done(result)) => completed(&result),
            Err(failure) => completed(&failed(&failure)),
        };
        let id = task.id().to_string();
        let job = task.job.clone();
        self.save(task.ended(payload))?;
        job.clean_up();
        // Another question may have been answered in the meantime.
        Ok(self.saved(&id)?.shown)
    }

    /// Fails unless there is a task `id`.
    pub fn check(&self, id: &str) -> Result<(), ErrorData> {
        self.saved(id).map(|_| ())
    }

    fn save(&self, task: SavedTask) -> Result<(), ErrorData> {
        self.0.save(task).map_err(unavailable)
    }

    fn saved(&self, id: &str) -> Result<SavedTask, ErrorData> {
        (self.0.get(id).map_err(unavailable)?)
            .ok_or_else(|| ErrorData::invalid_params(format!("There is no task {id}."), None))
    }
}

/// The error if the store does not work.
fn unavailable(error: io::Error) -> ErrorData {
    ErrorData::internal_error(format!("The tasks could not be reached: {error}"), None)
}

fn completed(result: &CallToolResult) -> TaskPayload {
    let result = match serde_json::to_value(result) {
        Ok(Value::Object(result)) => result,
        _ => Default::default(),
    };
    TaskPayload::Completed { result }
}
