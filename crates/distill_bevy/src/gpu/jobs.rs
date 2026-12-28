//! GPU work that the main world asks for, for an entity, and that the render world records.
//!
//! The main world asks for work by adding a request to an entity, which the render world reads
//! during extraction. In each frame, every job whose inputs have reached the GPU is recorded
//! into the same command encoder. That is submitted before the frame draws, and the main world
//! is told over a channel.
//!
//! Everything else that uses the GPU, including the desktop's compositor, waits for whatever was
//! submitted before it. A long job therefore records only a part in each frame, until it is
//! done: see `slabs`.
//!
//! A request is extracted once, unless it is replaced by one with another key. Jobs are
//! forgotten if their entity is despawned or their request is removed.

use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc,
};

use bevy::{
    diagnostic::FrameCount,
    ecs::{
        query::{QueryFilter, QueryItem, ReadOnlyQueryData},
        system::{StaticSystemParam, SystemParam, SystemParamItem},
    },
    platform::collections::HashMap,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_resource::{CommandEncoder, CommandEncoderDescriptor},
        renderer::{RenderDevice, RenderQueue},
    },
};

use crate::gpu::{on_demand::Compiler, support::FieldsUnavailable};

/// Identifies a request, for use as a [`RenderJob::Key`]. If the same thing is asked for again,
/// that is a new request, which is carried out again. Its results can be told apart from those
/// of the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestId(u64);

impl RequestId {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A kind of GPU work done for entities in the render world.
pub(crate) trait RenderJob: Send + Sync + 'static {
    /// What the render world reads from an entity that asks for the work.
    type Request: ReadOnlyQueryData + 'static;
    /// Which entities ask for the work.
    type Filter: QueryFilter + 'static;
    /// Distinguishes a request from the one that replaces it on the same entity, so that the new
    /// one is carried out too.
    type Key: Clone + PartialEq + Send + Sync + 'static;
    /// A request copied into the render world.
    type Job: Send + Sync + 'static;
    /// What the main world is told once a job has been submitted.
    type Done: Send + 'static;
    /// What the job needs from the render world while it is recorded.
    type Param: SystemParam + 'static;

    /// The name of the command encoder, for GPU debuggers.
    const LABEL: &'static str;

    fn key(request: &QueryItem<'_, '_, Self::Request>) -> Self::Key;

    fn job(request: QueryItem<'_, '_, Self::Request>) -> Self::Job;

    /// Records `job`. Returns `None` to be called again in the next frame. It does this in two
    /// cases: if something that it needs has not reached the GPU yet, in which case it does not
    /// touch `encoder`, or if it has only recorded part of the work, in which case `job`
    /// remembers how far it got.
    fn record(
        job: &mut Self::Job,
        param: &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Self::Done>;
}

/// A function to call once the frame's work has been submitted, or once the GPU has finished it.
type Then = Box<dyn FnOnce() + Send>;

/// The frame's command encoder. It is made when a job first records into it, so a frame with
/// nothing to do submits nothing. Everything that is recorded runs in order, before the frame
/// draws, even if [`Self::split`] divides it into several submissions.
pub(crate) struct Encoder<'a> {
    compiler: Compiler<'a>,
    label: &'static str,
    encoder: Option<CommandEncoder>,
    /// What was recorded before each split, in order.
    split: Vec<CommandEncoder>,
    after_submit: Vec<Then>,
    when_done: Vec<Then>,
}

impl<'a> Encoder<'a> {
    /// What compiles the shaders that a job needs in this frame.
    pub(crate) fn compiler(&self) -> Compiler<'a> {
        self.compiler
    }

    pub(crate) fn get(&mut self) -> &mut CommandEncoder {
        let (device, label) = (self.compiler.device, self.label);
        self.encoder.get_or_insert_with(|| {
            device.create_command_encoder(&CommandEncoderDescriptor { label: Some(label) })
        })
    }

    /// Ends the current submission, if anything has been recorded, so that what follows goes
    /// into another one. Each submission can then be timed, and can finish, separately.
    pub(crate) fn split(&mut self) {
        self.split.extend(self.encoder.take());
    }

    /// Calls `then` once this frame's encoder has been submitted.
    pub(crate) fn after_submit(&mut self, then: impl FnOnce() + Send + 'static) {
        self.after_submit.push(Box::new(then));
    }

    /// Calls `done` once the GPU has finished the work in this frame's encoder.
    pub(crate) fn when_done(&mut self, done: impl FnOnce() + Send + 'static) {
        self.when_done.push(Box::new(done));
    }
}

/// A job that has been submitted: its entity, the key of its request, and its result.
pub(crate) type Done<J> = (Entity, <J as RenderJob>::Key, <J as RenderJob>::Done);

/// The jobs that the render world has submitted, waiting for the main world to take them.
#[derive(Resource)]
pub(crate) struct JobsDone<J: RenderJob>(Mutex<mpsc::Receiver<Done<J>>>);

impl<J: RenderJob> JobsDone<J> {
    /// The jobs submitted since the last call. In the meantime, their entities may have been
    /// despawned, or may be asking for something else.
    pub(crate) fn take(&self) -> Vec<Done<J>> {
        let receiver = self.0.lock().unwrap_or_else(|e| e.into_inner());
        receiver.try_iter().collect()
    }
}

#[derive(Resource)]
struct DoneSender<J: RenderJob>(mpsc::Sender<Done<J>>);

/// The render world's queue. Its keys are entities of the main world.
#[derive(Resource)]
struct Jobs<J: RenderJob> {
    /// Jobs that have been extracted and are waiting for their inputs to reach the GPU.
    pending: HashMap<Entity, (J::Key, J::Job)>,
    /// Jobs that have been submitted. They are kept until the main world removes the request, so
    /// that they are not carried out again.
    submitted: HashMap<Entity, J::Key>,
}

impl<J: RenderJob> Default for Jobs<J> {
    fn default() -> Self {
        Self {
            pending: HashMap::default(),
            submitted: HashMap::default(),
        }
    }
}

/// The set in which all jobs are recorded in the render world, after assets have been prepared.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RecordJobs;

/// Sets up the queue, the extraction and the recording for `J`, and [`JobsDone<J>`] in the main
/// world. If there is no render world, no job is ever done.
pub(crate) fn add_render_jobs<J: RenderJob>(app: &mut App) {
    let (sender, receiver) = mpsc::channel();
    app.insert_resource(JobsDone::<J>(Mutex::new(receiver)));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(DoneSender::<J>(sender))
        .init_resource::<Jobs<J>>()
        .add_systems(ExtractSchedule, extract_jobs::<J>)
        .add_systems(
            Render,
            record_jobs::<J>
                .run_if(not(resource_exists::<FieldsUnavailable>))
                .in_set(RecordJobs)
                .after(RenderSystems::PrepareAssets)
                .before(RenderSystems::Render),
        );
}

type Requests<'w, 's, J> =
    Query<'w, 's, (Entity, <J as RenderJob>::Request), <J as RenderJob>::Filter>;

fn extract_jobs<J: RenderJob>(mut jobs: ResMut<Jobs<J>>, requests: Extract<Requests<J>>) {
    let Jobs { pending, submitted } = &mut *jobs;
    let current = |entity: Entity| {
        requests
            .get(entity)
            .ok()
            .map(|(_, request)| J::key(&request))
    };
    // Forget entities that were despawned, and those whose request is done or was replaced.
    pending.retain(|&entity, (key, _)| current(entity).as_ref() == Some(key));
    submitted.retain(|&entity, key| current(entity).as_ref() == Some(key));
    for (entity, request) in requests.iter() {
        if pending.contains_key(&entity) || submitted.contains_key(&entity) {
            continue;
        }
        pending.insert(entity, (J::key(&request), J::job(request)));
    }
}

/// Records every job whose inputs are on the GPU into one encoder, before this frame draws.
fn record_jobs<J: RenderJob>(
    mut jobs: ResMut<Jobs<J>>,
    mut param: StaticSystemParam<J::Param>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    frame: Res<FrameCount>,
    sender: Res<DoneSender<J>>,
) {
    let Jobs { pending, submitted } = &mut *jobs;
    let mut encoder = Encoder {
        compiler: Compiler {
            device: &device,
            frame: frame.0,
        },
        label: J::LABEL,
        encoder: None,
        split: Vec::new(),
        after_submit: Vec::new(),
        when_done: Vec::new(),
    };
    let mut done = Vec::new();
    pending.retain(
        |&entity, (key, job)| match J::record(job, &mut param, &device, &mut encoder) {
            Some(result) => {
                done.push((entity, key.clone(), result));
                false
            }
            None => true,
        },
    );
    encoder.split();
    for commands in encoder.split {
        queue.submit([commands.finish()]);
    }
    for then in encoder.after_submit {
        then();
    }
    for done in encoder.when_done {
        queue.on_submitted_work_done(done);
    }
    for (entity, key, result) in done {
        submitted.insert(entity, key.clone());
        // The receiver exists for as long as the app does.
        _ = sender.0.send((entity, key, result));
    }
}
