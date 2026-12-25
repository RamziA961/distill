//! GPU work asked for per entity in the main world and recorded in the render world.
//!
//! The main world asks by giving an entity a request, which the render world reads during
//! extraction. Each frame, every job whose inputs have reached the GPU is recorded into one
//! command encoder, submitted before the frame draws, and reported back to the main world
//! over a channel. Other programs' work, the desktop's compositor's too, waits for all
//! that was submitted before it, so a long job records a part each frame until it is done:
//! see `slabs`. A request is extracted once, unless it is replaced by one with another
//! key; jobs for entities that are despawned, or whose request is gone, are forgotten.

use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc,
};

use bevy::{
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

/// Tells a request from every other, for a [`RenderJob::Key`]: one asked for again is done
/// again, though it asks the same, and what it gives is told from what the one before did.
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
    /// What the render world reads from an entity that wants the work.
    type Request: ReadOnlyQueryData + 'static;
    /// Which entities want the work.
    type Filter: QueryFilter + 'static;
    /// Tells a request from the one that replaces it on the same entity, so the new one is
    /// done too.
    type Key: Clone + PartialEq + Send + Sync + 'static;
    /// A request copied into the render world.
    type Job: Send + Sync + 'static;
    /// What the main world hears once a job is submitted.
    type Done: Send + 'static;
    /// What recording a job reads in the render world.
    type Param: SystemParam + 'static;

    /// Names the command encoder, for GPU debuggers.
    const LABEL: &'static str;

    fn key(request: &QueryItem<'_, '_, Self::Request>) -> Self::Key;

    fn job(request: QueryItem<'_, '_, Self::Request>) -> Self::Job;

    /// Records `job`, or returns `None` to be called again next frame: while what it needs
    /// has not reached the GPU, leaving `encoder` untouched, or once it has recorded part of
    /// the work and keeps in `job` how far it got.
    fn record(
        job: &mut Self::Job,
        param: &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Self::Done>;
}

/// Called once the frame's work is submitted, or once the GPU has done it.
type Then = Box<dyn FnOnce() + Send>;

/// The frame's command encoder, made the first time a job records into it, so a frame with
/// nothing ready submits nothing. What is recorded runs in order, before the frame draws,
/// however many submissions [`Self::split`] makes of it.
pub(crate) struct Encoder<'a> {
    device: &'a RenderDevice,
    label: &'static str,
    encoder: Option<CommandEncoder>,
    /// What was recorded before each split, in order.
    split: Vec<CommandEncoder>,
    after_submit: Vec<Then>,
    when_done: Vec<Then>,
}

impl Encoder<'_> {
    pub(crate) fn get(&mut self) -> &mut CommandEncoder {
        let (device, label) = (self.device, self.label);
        self.encoder.get_or_insert_with(|| {
            device.create_command_encoder(&CommandEncoderDescriptor { label: Some(label) })
        })
    }

    /// Ends the submission recorded so far, if anything was, so what is recorded next goes in
    /// one of its own. Each can then be timed, and be done, on its own.
    pub(crate) fn split(&mut self) {
        self.split.extend(self.encoder.take());
    }

    /// Calls `then` once this frame's encoder is submitted.
    pub(crate) fn after_submit(&mut self, then: impl FnOnce() + Send + 'static) {
        self.after_submit.push(Box::new(then));
    }

    /// Calls `done` once the GPU has finished what this frame's encoder holds.
    pub(crate) fn when_done(&mut self, done: impl FnOnce() + Send + 'static) {
        self.when_done.push(Box::new(done));
    }
}

/// A job submitted: its entity, the key of the request it was for, and what it gave.
pub(crate) type Done<J> = (Entity, <J as RenderJob>::Key, <J as RenderJob>::Done);

/// What the render world has submitted, waiting in the main world to be taken.
#[derive(Resource)]
pub(crate) struct JobsDone<J: RenderJob>(Mutex<mpsc::Receiver<Done<J>>>);

impl<J: RenderJob> JobsDone<J> {
    /// Each job submitted since the last call. Its entity may since have been despawned, or
    /// ask for another.
    pub(crate) fn take(&self) -> Vec<Done<J>> {
        let receiver = self.0.lock().unwrap_or_else(|e| e.into_inner());
        receiver.try_iter().collect()
    }
}

#[derive(Resource)]
struct DoneSender<J: RenderJob>(mpsc::Sender<Done<J>>);

/// The render world's queue, keyed by the main-world entity.
#[derive(Resource)]
struct Jobs<J: RenderJob> {
    /// Extracted and waiting for their inputs to reach the GPU.
    pending: HashMap<Entity, (J::Key, J::Job)>,
    /// Submitted, until the main world drops the request; kept so it is not done again.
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

/// Where every job is recorded in the render world, after assets are prepared.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RecordJobs;

/// Sets up `J`'s queue, its extraction and its recording, and [`JobsDone<J>`] in the main
/// world. Without a render world nothing is ever done.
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
    // Forget entities that were despawned, or whose request is done or replaced.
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
    sender: Res<DoneSender<J>>,
) {
    let Jobs { pending, submitted } = &mut *jobs;
    let mut encoder = Encoder {
        device: &device,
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
        // The receiver lives as long as the app.
        _ = sender.0.send((entity, key, result));
    }
}
