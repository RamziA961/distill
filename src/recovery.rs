//! Keeping the open object's unsaved changes safe from a crash: a copy of them is kept while
//! there are any, and one left behind is offered when the app next starts.
//!
//! What there is to lose comes from [`Drafts`], and is put back through it; nothing else of
//! the app is known here, nor is this known to it. The copies are the [`Store`]'s.

use std::{io, time::Duration};

use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, poll_once},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use web_time::SystemTime;

use crate::{
    dialog, files,
    object::{Draft, Drafts},
};
pub use place::Place;
use store::{CopyFolder, LeftBehind, Store};
use timing::Timing;

// Each has the same functions.
#[cfg_attr(target_family = "wasm", path = "recovery/browser.rs")]
#[cfg_attr(not(target_family = "wasm"), path = "recovery/disk.rs")]
mod place;
mod store;
mod timing;

/// How often changes are looked for, and so about the most that is lost.
pub const EVERY: Duration = Duration::from_secs(2);

/// Keeps a copy of changes not saved, and offers those left behind.
pub struct RecoveryPlugin {
    /// Where every running app's copies are.
    pub place: Place,
    /// How often changes are looked for.
    pub every: Duration,
    /// Whether to offer copies left behind: not while the app has a job to do.
    pub offers: bool,
}

impl Plugin for RecoveryPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Recovery {
            store: Some(Store::new(self.place.clone())),
            work: None,
            kept: None,
            timing: Timing::new(self.every),
            left: LeftBehind::default(),
        })
        .add_systems(Update, keep);
        // A page is closed with no time for it. The browser asks first if there are changes to
        // lose, and they are offered back.
        if files::ON_DISK {
            app.add_systems(Last, forget_on_quitting);
        }
        if self.offers {
            app.add_systems(Startup, find_lost)
                .add_systems(EguiPrimaryContextPass, offer);
        }
    }
}

#[derive(Resource)]
struct Recovery {
    /// Gone while it has work to do, as writing must not hold up a frame.
    store: Option<Store>,
    work: Option<Task<(Store, Done)>>,
    /// What there is a copy of, if any.
    kept: Option<Draft>,
    timing: Timing,
    /// What is still to be offered.
    left: LeftBehind,
}

/// What the store can be asked for, off the frame.
enum Work {
    Find,
    /// Keep a copy of this as it was then, or none.
    Keep(Option<Draft>, SystemTime),
    Discard(CopyFolder),
}

/// What came of it.
enum Done {
    Found(io::Result<LeftBehind>),
    Kept(Option<Draft>, io::Result<()>),
    Discarded(io::Result<()>),
}

impl Work {
    async fn run(self, store: &mut Store) -> Done {
        match self {
            Self::Find => Done::Found(store.left_behind().await),
            Self::Keep(Some(draft), taken) => {
                let kept = store.keep(&draft, taken).await;
                Done::Kept(Some(draft), kept)
            }
            Self::Keep(None, _) => Done::Kept(None, store.forget().await),
            Self::Discard(copy) => Done::Discarded(store.discard(copy).await),
        }
    }
}

impl Recovery {
    /// Has the store do `work`, if it is not busy.
    fn start(&mut self, work: Work) {
        if let Some(mut store) = self.store.take() {
            self.work = Some(IoTaskPool::get().spawn(async move {
                let done = work.run(&mut store).await;
                (store, done)
            }));
        }
    }

    /// The store, once what it was doing is done: at once, if `wait`.
    fn store(&mut self, wait: bool) -> Option<&mut Store> {
        if let Some(work) = &mut self.work {
            let (store, done) = if wait {
                block_on(work)
            } else {
                block_on(poll_once(work))?
            };
            self.work = None;
            self.store = Some(store);
            self.take_in(done);
        }
        self.store.as_mut()
    }

    /// Whether the copy is of what is `unsaved`, or there is none and nothing to lose.
    fn is_up_to_date(&self, unsaved: Option<&Draft>) -> bool {
        match (unsaved, &self.kept) {
            (Some(unsaved), Some(kept)) => unsaved.is(kept),
            (None, None) => self.timing.is_clear(),
            _ => false,
        }
    }

    fn take_in(&mut self, done: Done) {
        match done {
            Done::Found(Ok(left)) => self.left = left,
            Done::Found(Err(error)) => {
                error!("Could not look for unsaved changes left behind: {error}");
            }
            Done::Discarded(Ok(())) => {}
            Done::Discarded(Err(error)) => error!("Could not remove a copy: {error}"),
            Done::Kept(draft, Ok(())) => {
                self.kept = draft;
                self.timing.worked();
            }
            Done::Kept(_, Err(error)) => {
                // What is there now is not known, so it is written again.
                self.kept = None;
                if self.timing.failed() {
                    error!("Could not keep a copy of unsaved changes: {error}");
                }
            }
        }
    }
}

/// Looks for copies left behind, off the frame, as they may be large.
fn find_lost(mut recovery: ResMut<Recovery>) {
    recovery.start(Work::Find);
}

/// Keeps the copy as the object is: written when it has changed, and gone once it is saved.
fn keep(mut recovery: ResMut<Recovery>, drafts: Drafts) {
    let recovery = &mut *recovery;
    if recovery.store(false).is_none() {
        return;
    }
    // Reading the object is not for every frame.
    if !recovery.timing.is_due(true) && !recovery.timing.is_due(false) {
        return;
    }
    let taken = SystemTime::now();
    // While it cannot be read, what there is a copy of may still be lost.
    let Ok(unsaved) = drafts.unsaved() else {
        return;
    };
    if !recovery.timing.is_due(unsaved.is_some()) {
        return;
    }
    recovery.timing.look();
    if !recovery.is_up_to_date(unsaved.as_ref()) {
        recovery.timing.start(unsaved.is_some());
        recovery.start(Work::Keep(unsaved, taken));
    }
}

/// Looks for changes this often from now on, for tests to put the next look off.
#[cfg(test)]
pub fn look_every(world: &mut World, every: Duration) {
    world.resource_mut::<Recovery>().timing.set_every(every);
}

/// Whether there is nothing to do until something changes, for tests to wait for.
#[cfg(test)]
pub fn is_at_rest(world: &mut World) -> bool {
    let at_rest = |recovery: Res<Recovery>, drafts: Drafts| {
        let unsaved = drafts.unsaved();
        recovery.work.is_none() && unsaved.is_ok_and(|it| recovery.is_up_to_date(it.as_ref()))
    };
    world.run_system_cached(at_rest).unwrap()
}

/// Leaves no copy when the app is closed as it should be, which asks about unsaved changes
/// first. One stopped otherwise, as from its terminal, leaves its copy.
fn forget_on_quitting(mut exits: MessageReader<AppExit>, mut recovery: ResMut<Recovery>) {
    if exits.read().any(AppExit::is_success)
        && let Some(store) = recovery.store(true)
        && let Err(error) = block_on(store.forget())
    {
        error!("Could not remove the copy of changes no longer wanted: {error}");
    }
}

/// Offers the copies left behind, one at a time, until one is restored.
fn offer(mut contexts: EguiContexts, mut recovery: ResMut<Recovery>, mut drafts: Drafts) -> Result {
    // Not over changes made meanwhile, such as by an agent: restoring would lose them.
    if (recovery.left.lost.is_empty() && recovery.left.unreadable.is_empty())
        || !matches!(drafts.unsaved(), Ok(None))
    {
        return Ok(());
    }
    // Restoring needs the store, with no copy of its own.
    if recovery.store(false).is_none() || !recovery.timing.is_clear() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let Some(lost) = recovery.left.lost.first() else {
        tell_of_unreadable(&ctx, &mut recovery);
        return Ok(());
    };
    let title = format!("Restore unsaved changes to {}?", lost.draft.name);
    let mut body = format!("distill closed before they were saved, {}.", ago(lost.age));
    if lost.saved_since {
        body += " The object has been saved since, so they may be older than what is in its \
                 file. If you restore them, Save will ask where to put them.";
    }
    let ((restore, discard), left) = dialog::show(&ctx, "recovery", &title, &body, |ui, _| {
        let restore = dialog::main_button(ui, "Restore");
        (restore, dialog::losing_button(ui, "Discard"))
    });
    if restore {
        let lost = recovery.left.lost.remove(0);
        let draft = lost.draft.clone();
        // The rest are offered at the next start, not over this one.
        recovery.left = LeftBehind::default();
        if let Some(store) = recovery.store(false) {
            store.adopt(lost);
        }
        recovery.kept = Some(draft.clone());
        recovery.timing.start(true);
        drafts.restore(draft);
    } else if discard {
        let copy = recovery.left.lost.remove(0).copy;
        recovery.start(Work::Discard(copy));
    } else if left {
        // Kept, and offered again at the next start.
        recovery.left = LeftBehind::default();
    }
    Ok(())
}

/// Tells of a copy that cannot be read, which may still be of use to someone.
fn tell_of_unreadable(ctx: &bevy_egui::egui::Context, recovery: &mut Recovery) {
    let Some(unreadable) = recovery.left.unreadable.first() else {
        return;
    };
    let body = format!(
        "distill closed before they were saved, and the copy it kept cannot be read: {}.\n\nIt \
         is in {}",
        unreadable.error,
        unreadable.copy.place()
    );
    let title = "Could not restore unsaved changes";
    let ((keep, discard), away) = dialog::show(ctx, "unreadable copy", title, &body, |ui, _| {
        let keep = dialog::main_button(ui, "Keep");
        (keep, dialog::losing_button(ui, "Discard"))
    });
    if discard {
        let copy = recovery.left.unreadable.remove(0).copy;
        recovery.start(Work::Discard(copy));
    } else if keep || away {
        // Told of again at the next start.
        recovery.left.unreadable.remove(0);
    }
}

/// How long ago something `age` old was, as it is said.
fn ago(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    let (count, unit) = match minutes {
        0 => return "moments ago".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_ago_is_said_in_one_unit() {
        for (seconds, said) in [
            (59, "moments ago"),
            (60, "1 minute ago"),
            (3599, "59 minutes ago"),
            (7200, "2 hours ago"),
            (90_000, "1 day ago"),
        ] {
            assert_eq!(ago(Duration::from_secs(seconds)), said);
        }
    }
}
