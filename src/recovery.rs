//! Keeping the open object's unsaved changes safe from a crash: a copy of them is kept while
//! there are any. One left behind is told of once, when the app next starts, and is in the
//! Restore [`menu`] from then on, among the last few.
//!
//! What there is to lose comes from [`Drafts`], and is put back through it; nothing else of
//! objects is known here, nor is this known to them. The copies are the [`Store`]'s.

use std::{io, sync::Arc, time::Duration};

use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, poll_once},
};
use bevy_egui::egui;
use distill_core::object::ObjectFileError;
use web_time::SystemTime;

use crate::{
    command::{CommandError, CommandFailed},
    editor::Icon,
    files,
    notice::{Kind, Notice, Notices},
    object::{Draft, DraftAnswered, Drafts},
};
pub use place::Place;
use store::{CopyFolder, Lost, MOST_KEPT, Store};
use timing::Timing;

// Each has the same functions.
#[cfg_attr(target_family = "wasm", path = "recovery/browser.rs")]
#[cfg_attr(not(target_family = "wasm"), path = "recovery/disk.rs")]
mod place;
mod store;
mod timing;

/// How often changes are looked for, and so about the most that is lost.
pub const EVERY: Duration = Duration::from_secs(2);

/// What the menu of copies left behind is called.
const MENU: &str = "Restore";
/// What the notice of them is about.
const NOTICE: &str = "unsaved changes";
/// How long it is shown for, in seconds.
const NOTICE_SECONDS: f32 = 10.0;

/// Keeps a copy of changes not saved, and offers those left behind.
pub struct RecoveryPlugin {
    /// Where every running app's copies are.
    pub place: Place,
    /// How often changes are looked for.
    pub every: Duration,
    /// Whether to look for copies left behind: not while the app has a job to do.
    pub offers: bool,
}

impl Plugin for RecoveryPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Recovery::new(self.place.clone(), self.every))
            .add_systems(Update, (tend, keep).chain());
        // A page is closed with no time for it. The browser asks first if there are changes to
        // lose, and they are offered back.
        if files::ON_DISK {
            app.add_systems(Last, forget_on_quitting);
        }
        if self.offers {
            app.add_systems(Startup, find_lost);
        }
    }
}

#[derive(Resource)]
pub struct Recovery {
    /// Gone while it has work to do, as writing must not hold up a frame.
    store: Option<Store>,
    work: Option<Task<(Store, Done)>>,
    /// What there is a copy of, if any.
    kept: Option<Draft>,
    timing: Timing,
    /// The copies left behind, the newest first.
    lost: Vec<Lost>,
    /// The one being restored, until the window says what came of it.
    wanted: Option<Wanted>,
    /// What was read of it, until it is asked to be opened.
    read: Option<Result<Draft, ObjectFileError>>,
    /// Copies of what is now open, needed until there is one of this app's.
    replaced: Vec<Arc<CopyFolder>>,
    /// Copies to remove.
    unwanted: Vec<Arc<CopyFolder>>,
    /// Whether the window waits on the user for something else.
    must_wait: bool,
}

struct Wanted {
    copy: Arc<CopyFolder>,
    taken: SystemTime,
    /// Whether it has been asked of the store.
    is_read: bool,
}

/// What the store can be asked for, off the frame.
enum Work {
    Find,
    /// Keep a copy of this as it was then, or none.
    Keep(Option<Draft>, SystemTime),
    Read(Arc<CopyFolder>),
    /// Note that the user was told of these.
    Tell(Vec<Arc<CopyFolder>>),
    Discard(Vec<Arc<CopyFolder>>),
}

/// What came of it.
enum Done {
    Found(io::Result<Vec<Lost>>),
    Kept(Option<Draft>, io::Result<()>),
    Read(Result<Draft, ObjectFileError>),
    Told(io::Result<()>),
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
            Self::Read(copy) => Done::Read(copy.read().await),
            Self::Tell(copies) => {
                let mut told = Ok(());
                for copy in copies {
                    told = told.and(copy.tell().await);
                }
                Done::Told(told)
            }
            Self::Discard(copies) => Done::Discarded(store.discard(copies).await),
        }
    }
}

impl Recovery {
    fn new(place: Place, every: Duration) -> Self {
        Self {
            store: Some(Store::new(place)),
            work: None,
            kept: None,
            timing: Timing::new(every),
            lost: Vec::new(),
            wanted: None,
            read: None,
            replaced: Vec::new(),
            unwanted: Vec::new(),
            must_wait: false,
        }
    }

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

    /// Has `copy`, one of those left behind, opened as soon as it can be, unless one is being
    /// restored already.
    fn restore(&mut self, copy: &Arc<CopyFolder>) {
        let lost = self.lost.iter().find(|lost| Arc::ptr_eq(&lost.copy, copy));
        if let (None, Some(lost)) = (&self.wanted, lost) {
            self.wanted = Some(Wanted {
                copy: lost.copy.clone(),
                taken: lost.taken,
                is_read: false,
            });
        }
    }

    /// Takes `copy` off those left behind.
    fn take_off(&mut self, copy: &Arc<CopyFolder>) {
        self.lost.retain(|lost| !Arc::ptr_eq(&lost.copy, copy));
    }

    /// Has `copy`, one of those left behind, removed, unless it is being restored.
    fn discard(&mut self, copy: Arc<CopyFolder>) {
        let wanted = self.wanted.as_ref();
        if !wanted.is_some_and(|wanted| Arc::ptr_eq(&wanted.copy, &copy)) {
            self.take_off(&copy);
            self.unwanted.push(copy);
        }
    }

    /// The same, of the open object as it is. Not if that cannot be read yet.
    fn is_up_to_date_with(&self, drafts: &Drafts) -> bool {
        let unsaved = drafts.unsaved();
        unsaved.is_ok_and(|unsaved| self.is_up_to_date(unsaved.as_ref()))
    }

    fn take_in(&mut self, done: Done) {
        match done {
            Done::Found(Ok(lost)) => self.lost = lost,
            Done::Found(Err(error)) => {
                error!("Could not look for unsaved changes left behind: {error}");
            }
            Done::Read(read) => self.read = Some(read),
            Done::Told(Ok(())) | Done::Discarded(Ok(())) => {}
            Done::Told(Err(error)) => warn!("Could not note that a copy was told of: {error}"),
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

/// Tells of the copies left behind, and restores and removes those asked for, a step at a time
/// as the store is free.
fn tend(
    mut recovery: ResMut<Recovery>,
    mut drafts: Drafts,
    mut answered: MessageReader<DraftAnswered>,
    mut notices: ResMut<Notices>,
    mut failures: MessageWriter<CommandFailed>,
) {
    let recovery = &mut *recovery;
    recovery.must_wait = drafts.must_wait();
    let answer = answered.read().last();
    if let Some(answer) = answer
        && let Some(Wanted { copy, .. }) = recovery.wanted.take()
        && answer.is_open
    {
        recovery.take_off(&copy);
        recovery.replaced.push(copy);
    }
    if recovery.store(false).is_none() {
        return;
    }
    // Not at once: what was restored is the open object from the next frame.
    if answer.is_none() && !recovery.replaced.is_empty() && recovery.is_up_to_date_with(&drafts) {
        recovery.unwanted.append(&mut recovery.replaced);
    }

    if let (Some(read), Some(wanted)) = (recovery.read.take(), &recovery.wanted) {
        match read {
            Ok(draft) => drafts.restore(draft, wanted.taken),
            Err(error) => {
                let place = wanted.copy.place();
                failures.write(CommandFailed(CommandError::new(format!(
                    "Could not restore unsaved changes: the copy cannot be read: {error}. It is \
                     in {place}"
                ))));
                recovery.wanted = None;
            }
        }
    }
    if let Some(wanted) = &mut recovery.wanted
        && !wanted.is_read
    {
        wanted.is_read = true;
        let copy = wanted.copy.clone();
        notices.dismiss(NOTICE);
        recovery.start(Work::Read(copy));
    } else if !recovery.unwanted.is_empty() {
        notices.dismiss(NOTICE);
        let unwanted = std::mem::take(&mut recovery.unwanted);
        recovery.start(Work::Discard(unwanted));
    } else if recovery.lost.iter().any(|lost| !lost.told) {
        let new: Vec<_> = recovery.lost.iter().filter(|lost| !lost.told).collect();
        notices.show(notice_of(&new));
        let copies: Vec<_> = new.iter().map(|lost| lost.copy.clone()).collect();
        for lost in &mut recovery.lost {
            lost.told = true;
        }
        recovery.start(Work::Tell(copies));
    }
}

/// Tells of `new`, the copies not told of before, and where they are.
fn notice_of(new: &[&Lost]) -> Notice {
    let whose = match new {
        [one] => one.name.clone().unwrap_or_else(|| "an object".to_string()),
        several => format!("{} objects", several.len()),
    };
    Notice {
        about: NOTICE,
        kind: Kind::Reminder,
        text: format!("Unsaved changes to {whose} are under {MENU}"),
        more: "At the top of the window".to_string(),
        seconds: NOTICE_SECONDS,
    }
}

/// The menu of copies left behind, each to restore or discard. It is greyed out while there are
/// none, or nowhere to keep them, and while one is being restored or the window waits on the
/// user.
pub fn menu(ui: &mut egui::Ui, recovery: Option<&mut Recovery>) {
    let Some(recovery) = recovery.filter(|recovery| !recovery.lost.is_empty()) else {
        ui.add_enabled(false, egui::Button::new(MENU))
            .on_disabled_hover_text("There are no unsaved changes from before");
        return;
    };
    if recovery.must_wait || recovery.wanted.is_some() {
        ui.add_enabled(false, egui::Button::new(MENU));
        return;
    }
    let (mut restore, mut discard) = (None, Vec::new());
    ui.menu_button(MENU, |ui| {
        for lost in &recovery.lost {
            ui.horizontal(|ui| {
                let name = lost.name.as_deref().unwrap_or("Cannot be read");
                let item = ui.button(format!("{name}, {}", ago(lost.taken)));
                let item = if lost.saved_since {
                    item.on_hover_text(
                        "The object has been saved since, so these changes may be older than \
                         what is in its file. Save will ask where to put them.",
                    )
                } else {
                    item
                };
                if item.clicked() {
                    restore = Some(lost.copy.clone());
                    ui.close();
                }
                let bin = ui.button(Icon::Remove.glyph());
                if bin.on_hover_text("Discard").clicked() {
                    discard.push(lost.copy.clone());
                }
            });
        }
        ui.separator();
        if recovery.lost.len() > 1 && ui.button("Discard all").clicked() {
            discard = recovery.lost.iter().map(|lost| lost.copy.clone()).collect();
        }
        ui.weak(format!("The last {MOST_KEPT} are kept"));
    });
    if let Some(copy) = restore {
        recovery.restore(&copy);
    }
    for copy in discard {
        recovery.discard(copy);
    }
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
        let reading = recovery.wanted.as_ref().is_some_and(|it| !it.is_read);
        let tending = reading || recovery.read.is_some() || !recovery.replaced.is_empty();
        let told = recovery.lost.iter().all(|lost| lost.told);
        (recovery.work.is_none() && !tending && told && recovery.unwanted.is_empty())
            && recovery.is_up_to_date_with(&drafts)
    };
    world.run_system_cached(at_rest).unwrap()
}

/// Leaves no copy when the app is closed as it should be, which asks about unsaved changes
/// first. One stopped otherwise, as from its terminal, leaves its copy.
fn forget_on_quitting(mut exits: MessageReader<AppExit>, mut recovery: ResMut<Recovery>) {
    if !exits.read().any(AppExit::is_success) {
        return;
    }
    let mut unwanted = std::mem::take(&mut recovery.unwanted);
    unwanted.append(&mut recovery.replaced);
    if let Some(store) = recovery.store(true)
        && let Err(error) =
            block_on(async { store.discard(unwanted).await.and(store.forget().await) })
    {
        error!("Could not remove the copy of changes no longer wanted: {error}");
    }
}

/// How long ago `then` was, as it is said.
fn ago(then: SystemTime) -> String {
    // The clock may have been set back since.
    let age = SystemTime::now().duration_since(then).unwrap_or_default();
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
    use distill_core::{
        WorkBox,
        object::{ObjectFile, SourceFile},
    };

    use super::*;

    /// What was opened is taken off the list, so it must be the one asked for.
    #[test]
    fn one_copy_is_restored_at_a_time() {
        let folder = std::env::temp_dir().join(format!("distill-one-{}", std::process::id()));
        let place = Place::in_folder(folder.clone());
        for name in ["a", "b"] {
            let draft = Draft {
                name: name.to_string(),
                path: None,
                file: ObjectFile {
                    steps: Vec::new(),
                    source: SourceFile::Blank(WorkBox::default()),
                },
            };
            block_on(Store::new(place.clone()).keep(&draft, SystemTime::now())).unwrap();
        }
        let mut recovery = Recovery::new(place.clone(), EVERY);
        recovery.lost = block_on(Store::new(place).left_behind()).unwrap();
        let copies: Vec<_> = recovery.lost.iter().map(|lost| lost.copy.clone()).collect();
        recovery.restore(&copies[0]);
        recovery.restore(&copies[1]);
        assert!(Arc::ptr_eq(
            &recovery.wanted.as_ref().unwrap().copy,
            &copies[0]
        ));
        recovery.discard(copies[0].clone());
        assert_eq!(recovery.lost.len(), 2, "it is being restored");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn how_long_ago_is_said_in_one_unit() {
        for (seconds, said) in [
            (50, "moments ago"),
            (60, "1 minute ago"),
            (3590, "59 minutes ago"),
            (7200, "2 hours ago"),
            (90_000, "1 day ago"),
        ] {
            assert_eq!(ago(SystemTime::now() - Duration::from_secs(seconds)), said);
        }
    }
}
