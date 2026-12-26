//! Keeping the open object's unsaved changes safe from a crash: a copy of them is kept while
//! there are any, and one left behind is offered when the app next starts.
//!
//! What there is to lose comes from [`Drafts`], and is put back through it; nothing else of
//! the app is known here, nor is this known to it. The copies are the [`Store`]'s.

use std::{io, time::Duration};

use bevy::{
    platform::time::Instant,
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

// Each has the same functions.
#[cfg_attr(target_family = "wasm", path = "recovery/browser.rs")]
#[cfg_attr(not(target_family = "wasm"), path = "recovery/disk.rs")]
mod place;
mod store;

/// How often changes are looked for, and so about the most that is lost.
pub const EVERY: Duration = Duration::from_secs(2);
/// How long it is at most between tries that fail.
const LONGEST_WAIT: Duration = Duration::from_mins(1);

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
            store: Slot::Here(Store::new(self.place.clone())),
            kept: None,
            every: self.every,
            looked: None,
            keeping: false,
            failures: 0,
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
    store: Slot,
    /// What there is a copy of, if any.
    kept: Option<Draft>,
    every: Duration,
    /// When changes were last looked for.
    looked: Option<Instant>,
    /// Whether a copy was last to be kept, not removed: there may be one, whatever came of it.
    keeping: bool,
    /// How many times in a row it could not be written or removed. Only the first is told of.
    failures: u32,
    /// What is still to be offered.
    left: LeftBehind,
}

/// The store, or the work under way with it, as writing must not hold up a frame.
enum Slot {
    Here(Store),
    Busy(Task<(Store, Done)>),
    /// While it goes from one to the other.
    Moving,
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
        self.store = match std::mem::replace(&mut self.store, Slot::Moving) {
            Slot::Here(mut store) => Slot::Busy(IoTaskPool::get().spawn(async move {
                let done = work.run(&mut store).await;
                (store, done)
            })),
            busy => busy,
        };
    }

    /// The store, once what it was doing is done: at once, if `wait`.
    fn store(&mut self, wait: bool) -> Option<&mut Store> {
        if let Slot::Busy(task) = &mut self.store {
            let (store, done) = if wait {
                block_on(task)
            } else {
                block_on(poll_once(task))?
            };
            self.store = Slot::Here(store);
            self.take_in(done);
        }
        match &mut self.store {
            Slot::Here(store) => Some(store),
            _ => None,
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
                self.failures = 0;
            }
            Done::Kept(_, Err(error)) => {
                // What is there now is not known, so it is written again.
                self.kept = None;
                self.failures += 1;
                if self.failures == 1 {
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
    let since = (recovery.looked).map_or(Duration::MAX, |looked| looked.elapsed());
    if since < recovery.every && !recovery.keeping {
        return;
    }
    let taken = SystemTime::now();
    // While it cannot be read, what there is a copy of may still be lost.
    let Ok(unsaved) = drafts.unsaved() else {
        return;
    };
    let wait = match (&unsaved, recovery.keeping) {
        // At once, as a page may be closed just after saving, and would offer it back.
        (None, true) => Duration::ZERO,
        (Some(_), false) => recovery.every,
        _ => until_next(recovery.every, recovery.failures),
    };
    if since < wait {
        return;
    }
    recovery.looked = Some(Instant::now());
    let same = match (&unsaved, &recovery.kept) {
        (Some(unsaved), Some(kept)) => unsaved.is(kept),
        (None, None) => !recovery.keeping && recovery.failures == 0,
        _ => false,
    };
    if !same {
        recovery.keeping = unsaved.is_some();
        recovery.start(Work::Keep(unsaved, taken));
    }
}

/// How long to wait before looking again: longer after each of the last `failures`, as each
/// try may write a large mesh.
fn until_next(every: Duration, failures: u32) -> Duration {
    every
        .saturating_mul(2_u32.saturating_pow(failures))
        .min(every.max(LONGEST_WAIT))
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
    if recovery.store(false).is_none() || recovery.kept.is_some() || recovery.failures > 0 {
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
    let ((restore, discard), left) = dialog::show(&ctx, "recovery", &title, &body, |ui| {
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
        recovery.keeping = true;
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
    let ((keep, discard), away) = dialog::show(ctx, "unreadable copy", title, &body, |ui| {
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
    fn tries_that_fail_come_further_apart() {
        let waits = [0, 1, 2, 5, 40].map(|failures| until_next(EVERY, failures).as_secs());
        assert_eq!(waits, [2, 4, 8, 60, 60]);
    }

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
