//! Tests of tasks, by themselves and through a whole server.

use std::sync::mpsc;

use distill_protocol::{Answer, Status, method};
use rmcp::{
    ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CancelTaskParams, ClientCapabilities,
        ClientConfig, GetTaskParams, Implementation, UpdateTaskParams,
    },
    service::{RoleClient, RunningService},
};
use serde_json::json;

use super::*;
use crate::{
    Distill,
    testing::{NEVER, empty_library, exporting, session, working},
    tools,
    updates::Updates,
};

/// An export in the window of `session`.
fn export(session: &Session) -> Job {
    let app = session.app(false).unwrap();
    Job::start(&app, "export_mesh", json!({})).unwrap()
}

/// A task for `job` that lives for `lives`.
fn saved(job: Job, id: &str, lives: Duration) -> SavedTask {
    let task = Task::new(id, TaskStatus::Working, "", "").with_ttl_ms(lives.as_millis() as u64);
    SavedTask {
        shown: DetailedTask::new(task, TaskPayload::Working),
        job,
    }
}

/// Asks how the task is doing until it has ended.
fn ended(tasks: &Tasks, session: &Session, id: &str) -> DetailedTask {
    loop {
        let shown = tasks.get(session, id).unwrap();
        if shown.status() != TaskStatus::Working {
            return shown;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_task_has_the_result_once_the_window_is_done() {
    let session = exporting("task", Duration::from_secs(2));
    let tasks = Tasks::new(MemoryStore::default());
    let task = tasks.add(export(&session), "Waiting".into()).unwrap();
    let shown = tasks.get(&session, &task.task_id).unwrap();
    assert_eq!(shown.status(), TaskStatus::Working);
    assert_eq!(shown.task.status_message.as_deref(), Some("Exporting"));
    let shown = ended(&tasks, &session, &task.task_id);
    let TaskPayload::Completed { result } = &shown.payload else {
        panic!("{shown:?}");
    };
    assert!(json!(result).to_string().contains("/out/cow.stl"));
    // The result can be asked for again.
    assert_eq!(tasks.get(&session, &task.task_id).unwrap(), shown);
    // It cannot be cancelled any more.
    tasks.cancel(&task.task_id).unwrap();
    assert_eq!(tasks.get(&session, &task.task_id).unwrap(), shown);
}

/// The picture is a file that the window has written, which nobody needs after that.
#[test]
fn a_task_for_a_picture_keeps_it_and_removes_the_file() {
    let (sender, paths) = mpsc::channel();
    let session = working("render", Duration::ZERO, move |start| {
        let path = start.params.unwrap()["path"].as_str().unwrap().to_string();
        std::fs::write(&path, "a picture").unwrap();
        sender.send(path).unwrap();
        (json!({}), Status::default())
    });
    let job = Job::start(&session.app(false).unwrap(), "render", json!({})).unwrap();
    let tasks = Tasks::new(MemoryStore::default());
    let id = tasks.add(job, "Drawing".into()).unwrap().task_id;
    for _ in 0..2 {
        let shown = json!(tasks.get(&session, &id).unwrap());
        let image = crate::base64::encode(b"a picture");
        assert!(shown.to_string().contains(&image), "{shown}");
    }
    assert!(!std::path::Path::new(&paths.recv().unwrap()).exists());
}

#[test]
fn a_task_whose_window_has_closed_ends_with_an_error() {
    let session = exporting("gone", NEVER);
    let tasks = Tasks::new(MemoryStore::default());
    let mut job = json!(export(&session));
    job["window"] = json!(2);
    let job = serde_json::from_value(job).unwrap();
    let id = tasks.add(job, "Exporting".into()).unwrap().task_id;
    let shown = tasks.get(&session, &id).unwrap();
    let TaskPayload::Completed { result } = &shown.payload else {
        panic!("{shown:?}");
    };
    assert_eq!(result["isError"], true);
}

/// The window goes on with the work, so the result can still come.
#[test]
fn a_window_that_does_not_answer_once_does_not_end_the_task() {
    let asked = std::sync::atomic::AtomicBool::new(false);
    let session = session("silent", move |request| {
        // This is not an answer to the first question, as if the connection had broken.
        let is_first = !asked.load(std::sync::atomic::Ordering::Relaxed);
        Answer::Result(match &*request.method {
            method::START => json!({ "work": 0 }),
            _ if is_first => {
                asked.store(true, std::sync::atomic::Ordering::Relaxed);
                json!("nonsense")
            }
            _ => json!({ "done": { "answer": "written", "status": Status::default() } }),
        })
    });
    let tasks = Tasks::new(MemoryStore::default());
    let id = tasks.add(export(&session), "".into()).unwrap().task_id;
    let first = tasks.get(&session, &id).unwrap();
    assert_eq!(first.status(), TaskStatus::Working);
    let second = tasks.get(&session, &id).unwrap();
    assert_eq!(second.status(), TaskStatus::Completed);
}

/// A store in a database could keep them like this.
#[test]
fn a_task_can_be_saved_as_json() {
    let session = exporting("json", NEVER);
    let app = session.app(false).unwrap();
    let tasks = ["export_mesh", "render", "measure", "undo", "view"]
        .map(|name| saved(Job::start(&app, name, json!({})).unwrap(), name, KEPT));
    let ended = tasks[0].clone().ended(TaskPayload::Cancelled);
    for task in tasks.into_iter().chain([ended]) {
        let json = serde_json::to_string(&task).unwrap();
        assert_eq!(serde_json::from_str::<SavedTask>(&json).unwrap(), task);
    }
}

/// An answer about a task can arrive after the task was cancelled.
#[test]
fn a_task_that_has_ended_is_not_replaced() {
    let session = exporting("ended", NEVER);
    let store = MemoryStore::default();
    let task = saved(export(&session), "a", KEPT);
    store.save(task.clone()).unwrap();
    store
        .save(task.clone().ended(TaskPayload::Cancelled))
        .unwrap();
    store.save(task).unwrap();
    let saved = store.get("a").unwrap().unwrap();
    assert_eq!(saved.shown.status(), TaskStatus::Cancelled);
}

#[test]
fn old_tasks_are_forgotten() {
    let session = exporting("old", NEVER);
    let store = MemoryStore::default();
    let job = export(&session);
    store
        .save(saved(job.clone(), "old", Duration::ZERO))
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    store.save(saved(job, "new", KEPT)).unwrap();
    assert_eq!(store.get("old").unwrap(), None);
    assert!(store.get("new").unwrap().is_some());
}

/// A store that cannot be reached.
struct Broken;

impl TaskStore for Broken {
    fn save(&self, _: SavedTask) -> io::Result<()> {
        Err(io::Error::other("no connection"))
    }

    fn get(&self, _: &str) -> io::Result<Option<SavedTask>> {
        Err(io::Error::other("no connection"))
    }
}

#[test]
fn a_store_that_fails_is_an_error_and_not_a_missing_task() {
    let session = exporting("broken", NEVER);
    let tasks = Tasks::new(Broken);
    let added = tasks.add(export(&session), "Exporting".into()).unwrap_err();
    let asked = tasks.get(&session, "a").unwrap_err();
    for error in [added, asked] {
        assert!(error.message.contains("no connection"), "{error:?}");
    }
}

/// Without tasks, this is all that the agent's program hears until the tool is done.
#[test]
fn an_export_is_waited_for_and_the_agent_hears_of_it() {
    let session = exporting("tool", Duration::from_millis(1500));
    let (sender, sent) = mpsc::channel();
    let mut updates = Updates::new(move |seconds, what| {
        sender.send((seconds, what.to_string())).unwrap();
    });
    let library = empty_library();
    let name = "export_mesh";
    let called = tools::call(&library, &session, name, json!({}), &mut updates, None);
    let CallToolResponse::Complete(result) = called.unwrap() else {
        panic!("there are no tasks");
    };
    assert!(json!(result).to_string().contains("/out/cow.stl"));
    let sent: Vec<_> = sent.try_iter().collect();
    assert!(
        matches!(&*sent, [(1.0.., what), ..] if what == "Exporting"),
        "{sent:?}"
    );
}

/// Connects an agent's program with these `capabilities` to a server with `session`, which keeps
/// tasks in `tasks`.
async fn connect(
    session: Session,
    capabilities: ClientCapabilities,
    tasks: Option<Tasks>,
) -> RunningService<RoleClient, ClientConfig> {
    let server = Distill {
        library: empty_library().into(),
        session: session.into(),
        tasks: tasks.map(Into::into),
    };
    let (here, there) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move { server.serve(there).await.unwrap().waiting().await });
    ClientConfig::new(capabilities, Implementation::new("test", "1"))
        .serve(here)
        .await
        .unwrap()
}

fn knows_tasks() -> ClientCapabilities {
    ClientCapabilities::builder().enable_tasks().build()
}

fn run(test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    runtime.unwrap().block_on(test);
}

#[test]
fn any_tool_that_takes_long_becomes_a_task_which_can_be_cancelled() {
    run(async {
        let tasks = Tasks::new(MemoryStore::default());
        let client = connect(exporting("long", NEVER), knows_tasks(), Some(tasks)).await;
        let peer = client.peer();
        // These are asked at the same time, as each takes `AT_ONCE`.
        let call = |name| peer.call_tool_once(CallToolRequestParams::new(name));
        let called = tokio::join!(call("export_mesh"), call("render"), call("undo"));
        for called in [called.0, called.1, called.2] {
            let CallToolResponse::Task(created) = called.unwrap() else {
                panic!("it takes longer than any test");
            };
            let id = created.task.task_id;
            let get = || peer.get_task(GetTaskParams::new(&*id));
            assert_eq!(get().await.unwrap().task.status(), TaskStatus::Working);
            let cancel = CancelTaskParams::new(&*id);
            peer.cancel_task(cancel).await.unwrap();
            assert_eq!(get().await.unwrap().task.status(), TaskStatus::Cancelled);
        }
    });
}

#[test]
fn a_task_that_is_not_there_is_an_error() {
    run(async {
        let tasks = Tasks::new(MemoryStore::default());
        let client = connect(exporting("unknown", NEVER), knows_tasks(), Some(tasks)).await;
        let peer = client.peer();
        assert!(peer.get_task(GetTaskParams::new("a")).await.is_err());
        assert!(peer.cancel_task(CancelTaskParams::new("a")).await.is_err());
        let update = UpdateTaskParams::new("a", Default::default());
        assert!(peer.update_task(update).await.is_err());
    });
}

/// This is so if either the agent's program or the server has no tasks.
#[test]
fn without_tasks_the_call_waits_for_the_result() {
    run(async {
        let tasks = Tasks::new(MemoryStore::default());
        let time = AT_ONCE + Duration::from_secs(1);
        let (one, other) = tokio::join!(
            connect(
                exporting("program-without", time),
                ClientCapabilities::default(),
                Some(tasks)
            ),
            connect(exporting("server-without", time), knows_tasks(), None),
        );
        let call = |client: &RunningService<RoleClient, ClientConfig>| {
            let peer = client.peer().clone();
            async move {
                peer.call_tool_once(CallToolRequestParams::new("export_mesh"))
                    .await
            }
        };
        let called = tokio::join!(call(&one), call(&other));
        for called in [called.0, called.1] {
            let CallToolResponse::Complete(result) = called.unwrap() else {
                panic!("there are no tasks");
            };
            assert!(json!(result).to_string().contains("/out/cow.stl"));
        }
    });
}
