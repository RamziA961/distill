//! `distill/start`, `distill/work` and `distill/cancel`: work that the window does in its own time.
//!
//! Some of what clients ask for cannot be done at once. A render first waits for the steps to run,
//! and an export can take hours. A client can therefore *start* a method, and gets a number to ask
//! about it with. The window goes on by itself, so it does not matter whether anyone asks.
//!
//! What is started waits in one queue, and methods are called in that order, at most one in each
//! frame. A change therefore cannot overtake an export that was started before it.
//!
//! - An export copies the model when it starts, so the queue then goes on. A picture shows the model
//!   as it is a few frames later, so the queue waits until the picture is written.
//! - An export that cannot start yet lets the methods behind it pass that only look at the model. The
//!   first one that could change it has to wait.
//!
//! Work can be cancelled while it waits in the queue. Once it has begun, only an export can be
//! cancelled, because everything else is done within moments. If the user turns off agents, the work
//! that is still waiting is refused, and a running export is cancelled.

use std::{
    collections::VecDeque,
    ops::ControlFlow,
    path::PathBuf,
    time::{Duration, Instant},
};

use bevy::prelude::*;
use bevy_remote::{
    BrpError, BrpResult, RemoteLast, RemoteMethodSystemId, RemoteMethods, RemoteSystems,
};
use distill_local::settings::AGENTS_OFF;
use distill_protocol::{
    CommandKind, Effect, Finished, NOT_READY, Outcome, Progress, Request, Screenshot, StartParams,
    Status, WaitForSteps, Work, method,
};
use serde_json::{Value, json};

use super::{METHODS, answer, capture::Picture, failed, invalid, parse, refused};
use crate::{error::UserError, object::is_running, output::AgentExports, settings::Stored};

/// How long to wait for the steps to run. After that, the work goes on without them.
const STEPS_PATIENCE: Duration = Duration::from_secs(30);

/// How long to try a command again that is refused as not ready, such as an export while another one
/// is under way. Meanwhile, nothing else that was started is done.
const READY_PATIENCE: Duration = Duration::from_secs(120);

/// How long to wait for a picture. It usually takes a few frames, but the shaders that it needs are
/// compiled first, and some computers take long to do that.
const PICTURE_PATIENCE: Duration = Duration::from_secs(60);

/// How many results are kept for clients that ask late.
const RESULTS_KEPT: usize = 500;

/// What work says while it waits for the steps.
const STEPS: &str = "Waiting for the steps to run";

/// Carries on with the work that was started.
pub(super) struct WorkPlugin;

impl Plugin for WorkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Queue>().add_systems(
            RemoteLast,
            // What was started in one frame begins in the next. By then, the app has noticed what
            // the work before it has changed.
            advance.before(RemoteSystems::ProcessRequests),
        );
    }
}

/// All work that was started in this window.
#[derive(Resource, Default)]
pub(super) struct Queue {
    /// How much has been started so far, which is the number of the next one.
    started: usize,
    /// What waits for its method to be called, first come, first served.
    waiting: VecDeque<Queued>,
    /// What goes on after its method was called.
    begun: Vec<Begun>,
    /// How the last ones ended, the oldest first.
    done: VecDeque<(usize, BrpResult<Finished>)>,
}

/// Work whose method has not been called yet.
struct Queued {
    work: usize,
    request: Request,
    steps: WaitForSteps,
    /// Since when it could have been called, had it not had to wait for anything itself.
    first_since: Option<Instant>,
    waits_for: String,
}

/// Work whose method has been called.
struct Begun {
    work: usize,
    since: Instant,
    finished: Finished,
    until: Until,
}

/// When work is done whose method has been called.
enum Until {
    /// Once the steps have run.
    Settled,
    /// Once the export with this number is done.
    Exported(usize),
    /// Once nothing works on this picture any more.
    Written(PathBuf),
}

/// Puts a method in the queue, and answers with the number of the work.
pub(super) fn start(In(request): In<Option<Value>>, mut queue: ResMut<Queue>) -> BrpResult {
    let folder = request.as_ref().and_then(|request| request.get("folder"));
    let folder = folder.and_then(Value::as_str).map(PathBuf::from);
    let StartParams {
        method,
        params,
        steps,
    } = parse(request)?;
    if !method.starts_with(METHODS)
        || [method::START, method::WORK, method::CANCEL].contains(&&*method)
    {
        return Err(invalid(format!("{method} cannot be started.")));
    }
    let work = queue.started;
    queue.started += 1;
    queue.waiting.push_back(Queued {
        work,
        request: Request {
            method,
            params,
            folder,
        },
        steps,
        first_since: None,
        waits_for: "Waiting for earlier work".into(),
    });
    answer(Work { work })
}

/// Says how far some work has got.
pub(super) fn progress(In(request): In<Option<Value>>, queue: Res<Queue>) -> BrpResult {
    let Work { work } = parse(request)?;
    if let Some((_, result)) = queue.done.iter().find(|(number, _)| *number == work) {
        return answer(Progress::Done(Box::new(result.clone()?)));
    }
    let queued = queue.waiting.iter().find(|queued| queued.work == work);
    let begun = queue.begun.iter().find(|begun| begun.work == work);
    let waits_for = queued
        .map(|queued| &*queued.waits_for)
        .or(begun.map(|begun| begun.until.waits_for()));
    match waits_for {
        Some(waits_for) => answer(Progress::Waiting(waits_for.into())),
        None => Err(refused(&format!(
            "Work {work} was not started in this window, or its result is no longer kept."
        ))),
    }
}

/// Cancels work that is still waiting, or an export that is under way. Anything else is left alone.
pub(super) fn cancel(
    In(request): In<Option<Value>>,
    mut queue: ResMut<Queue>,
    mut exports: ResMut<AgentExports>,
) -> BrpResult {
    let Work { work } = parse(request)?;
    if let Some(place) = queue.waiting.iter().position(|queued| queued.work == work) {
        queue.waiting.remove(place);
        let why = "It was cancelled before it began, so nothing was done.";
        queue.finish(work, Err(failed(&UserError::cancelled(why))));
    } else if let Some(begun) = queue.begun.iter().find(|begun| begun.work == work)
        && let Until::Exported(export) = begun.until
    {
        exports.cancel(export);
    }
    answer(())
}

/// Goes on with the work as far as possible in this frame.
fn advance(world: &mut World) {
    world.resource_scope(|world, mut queue: Mut<Queue>| {
        let under_way: Vec<usize> = (queue.begun.iter())
            .filter_map(|begun| match begun.until {
                Until::Exported(export) => Some(export),
                _ => None,
            })
            .collect();
        // An export may take hours, and agents cannot cancel it themselves once they are turned off.
        if !under_way.is_empty() && are_agents_off(world) {
            let mut exports = world.resource_mut::<AgentExports>();
            for export in under_way {
                exports.cancel(export);
            }
        }
        for begun in std::mem::take(&mut queue.begun) {
            match begun.go_on(world) {
                ControlFlow::Break((work, result)) => queue.finish(work, result),
                ControlFlow::Continue(begun) => queue.begun.push(begun),
            }
        }
        let is_drawing = (queue.begun.iter()).any(|begun| matches!(begun.until, Until::Written(_)));
        if !is_drawing {
            queue.call_next(world);
        }
    });
}

impl Queue {
    fn finish(&mut self, work: usize, result: BrpResult<Finished>) {
        if self.done.len() == RESULTS_KEPT {
            self.done.pop_front();
        }
        self.done.push_back((work, result));
    }

    /// Calls the method of the first in line that can be called now.
    fn call_next(&mut self, world: &mut World) {
        let mut place = 0;
        while let Some(next) = self.waiting.remove(place) {
            let Some(next) = self.call_or_wait(world, next) else {
                return;
            };
            let can_be_passed = next.is_export();
            self.waiting.insert(place, next);
            place += 1;
            let only_looks = |queued: &Queued| !queued.may_change_object();
            if !(can_be_passed && self.waiting.get(place).is_some_and(only_looks)) {
                return;
            }
        }
    }

    /// Calls the method of `next`, or gives it back if it still has to wait.
    fn call_or_wait(&mut self, world: &mut World, mut next: Queued) -> Option<Queued> {
        if are_agents_off(world) {
            self.finish(next.work, Err(refused(AGENTS_OFF)));
            return None;
        }
        let waited = next.first_since.get_or_insert_with(Instant::now).elapsed();
        if next.steps == WaitForSteps::Before && waited < STEPS_PATIENCE && is_running(world) {
            next.waits_for = STEPS.into();
            return Some(next);
        }
        let called = match call(world, &next.request) {
            Err(error) if error.code == NOT_READY && waited < READY_PATIENCE => {
                next.waits_for = error.message;
                return Some(next);
            }
            called => called,
        };
        let Queued {
            work,
            request,
            steps,
            ..
        } = next;
        let finished = called.and_then(|answer| {
            let status = status(world)?;
            Ok(Finished { answer, status })
        });
        match finished {
            Ok(finished) => match Until::after(&request.method, &finished.answer, steps) {
                Some(until) => self.begun.push(Begun {
                    work,
                    since: Instant::now(),
                    finished,
                    until,
                }),
                None => self.finish(work, Ok(finished)),
            },
            Err(error) => self.finish(work, Err(error)),
        }
        None
    }
}

impl Queued {
    fn is_export(&self) -> bool {
        let command = (self.request.params.as_ref()).and_then(|params| params["command"].as_str());
        self.request.method == method::COMMAND
            && command
                .and_then(|command| command.parse().ok())
                .is_some_and(|kind: CommandKind| kind.effect() == Effect::Exports)
    }

    fn may_change_object(&self) -> bool {
        [method::COMMAND, method::ACTION].contains(&&*self.request.method)
    }
}

impl Until {
    /// What to wait for after `method` was called and has given this `answer`, if anything.
    fn after(method: &str, answer: &Value, steps: WaitForSteps) -> Option<Self> {
        match method {
            method::RENDER | method::SCREENSHOT => {
                let Screenshot { path } = serde_json::from_value(answer.clone()).ok()?;
                return Some(Self::Written(path));
            }
            method::COMMAND => {
                let outcome = serde_json::from_value(answer.clone());
                if let Ok(Outcome::Exporting { export }) = outcome {
                    return Some(Self::Exported(export));
                }
            }
            _ => {}
        }
        (steps == WaitForSteps::After).then_some(Self::Settled)
    }

    fn waits_for(&self) -> &'static str {
        match self {
            Self::Settled => STEPS,
            Self::Exported(_) => "Exporting",
            Self::Written(_) => "Waiting for the picture",
        }
    }
}

impl Begun {
    /// The number and the result if it is done, or else the same work again.
    fn go_on(mut self, world: &mut World) -> ControlFlow<(usize, BrpResult<Finished>), Self> {
        let waited = self.since.elapsed();
        let result = match &self.until {
            Until::Settled if waited < STEPS_PATIENCE && is_running(world) => {
                return ControlFlow::Continue(self);
            }
            Until::Settled => status(world).map(|status| {
                self.finished.status = status;
                self.finished
            }),
            Until::Exported(export) => match world.resource::<AgentExports>().result(*export) {
                Ok(None) => return ControlFlow::Continue(self),
                Ok(Some(exported)) => answer(Outcome::from(exported.clone())).map(|answer| {
                    self.finished.answer = answer;
                    self.finished
                }),
                Err(error) => Err(failed(&error)),
            },
            Until::Written(path) => {
                let mut pictures = world.query::<&Picture>();
                let is_drawn = pictures.iter(world).all(|picture| picture.0 != *path);
                if !is_drawn && waited < PICTURE_PATIENCE {
                    return ControlFlow::Continue(self);
                }
                match is_drawn && path.exists() {
                    true => Ok(self.finished),
                    false => Err(BrpError::internal(format!(
                        "The picture could not be written to {}.",
                        path.display()
                    ))),
                }
            }
        };
        ControlFlow::Break((self.work, result))
    }
}

/// Whether the user has turned off agents, perhaps after some of the work was started.
fn are_agents_off(world: &World) -> bool {
    (world.get_resource::<Stored>()).is_some_and(|stored| !stored.agents())
}

/// Calls the method that `request` names, just as if a client had called it directly.
fn call(world: &mut World, request: &Request) -> BrpResult {
    let methods = world.resource::<RemoteMethods>();
    let Some(&RemoteMethodSystemId::Instant(system)) = methods.get(&request.method) else {
        return Err(invalid(format!("There is no method {}.", request.method)));
    };
    let request = serde_json::to_value(request).map_err(BrpError::internal)?;
    match world.run_system_with(system, Some(request)) {
        Ok(result) => result,
        Err(error) => Err(BrpError::internal(error.to_string())),
    }
}

fn status(world: &mut World) -> BrpResult<Status> {
    let request = Request {
        method: method::STATUS.into(),
        params: Some(json!({})),
        folder: None,
    };
    serde_json::from_value(call(world, &request)?).map_err(BrpError::internal)
}

#[cfg(test)]
mod tests;
