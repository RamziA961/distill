//! Keeps the unsaved changes of the open object safe from a crash. While there are any, a copy
//! of them is kept. If a copy is left behind, the user is told about it once, when the app next
//! starts. From then on, it is in the Restore [`menu`] with the last few others.
//!
//! The changes come from [`Drafts`], and are also restored through it. This module knows nothing
//! else about objects, and they know nothing about it. The copies themselves are handled by the
//! [`Store`].

use std::{io, sync::Arc, time::Duration};

use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, poll_once},
};
use bevy_egui::egui;
use distill_core::object::ObjectFileError;
use web_time::SystemTime;

use crate::{
    command::CommandFailed,
    error::UserError,
    files,
    object::{Draft, DraftAnswered, Drafts},
    ui::{
        notice::{Kind, Notice, Notices},
        object_window::Waiting,
        theme::Icon,
    },
};
pub use place::Place;
use store::{CopyFolder, Lost, MOST_KEPT, Store};
use timing::Timing;

// Both modules have the same functions.
#[cfg_attr(target_family = "wasm", path = "recovery/browser.rs")]
#[cfg_attr(not(target_family = "wasm"), path = "recovery/disk.rs")]
mod place;
mod store;
mod timing;

/// How often to look for changes. This is also about the most work that can be lost.
pub const EVERY: Duration = Duration::from_secs(2);

/// The name of the menu with the copies that were left behind.
const MENU: &str = "Restore";
/// The subject of the notice about them.
const NOTICE: &str = "unsaved changes";
/// How long the notice is shown, in seconds.
const NOTICE_SECONDS: f32 = 10.0;

/// Keeps a copy of unsaved changes, and offers to restore copies that were left behind.
pub struct RecoveryPlugin {
    /// Where the copies of every running app are.
    pub place: Place,
    /// How often to look for changes.
    pub every: Duration,
    /// Whether to look for copies that were left behind. This is off while the app has a job to
    /// do.
    pub offers: bool,
}

impl Plugin for RecoveryPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Recovery::new(self.place.clone(), self.every))
            .add_systems(Update, (tend, keep).chain());
        // In a browser, there is no time for this when the page closes. The browser asks first
        // if there are unsaved changes, and they are offered again later.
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
    /// The store, or `None` while it is working. It works in the background, because writing
    /// must not delay a frame.
    store: Option<Store>,
    work: Option<Task<(Store, Done)>>,
    /// What the current copy contains, if there is one.
    kept: Option<Draft>,
    timing: Timing,
    /// Whether the user has just been told about copies that were left behind, or `None` until
    /// they have been looked for.
    has_news: Option<bool>,
    /// The copies that were left behind, newest first.
    lost: Vec<Lost>,
    /// The copy that is being restored, until the window says what happened to it.
    wanted: Option<Wanted>,
    /// The content of the copy, from when it has been read until the window is asked to open it.
    read: Option<Result<Draft, ObjectFileError>>,
    /// Copies of what is now open. They are needed until this app has a copy of its own.
    replaced: Vec<Arc<CopyFolder>>,
    /// Copies to remove.
    unwanted: Vec<Arc<CopyFolder>>,
    /// Whether the window is waiting for the user to answer something else.
    must_wait: bool,
}

struct Wanted {
    copy: Arc<CopyFolder>,
    taken: SystemTime,
    /// Whether the store has been asked to read it.
    is_read: bool,
}

/// What the store can be asked to do in the background.
enum Work {
    Find,
    /// Keep a copy of this draft as it was at this time, or no copy.
    Keep(Option<Draft>, SystemTime),
    Read(Arc<CopyFolder>),
    /// Remember that the user has been told about these.
    Tell(Vec<Arc<CopyFolder>>),
    Discard(Vec<Arc<CopyFolder>>),
}

/// The result of the work.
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
            has_news: None,
            lost: Vec::new(),
            wanted: None,
            read: None,
            replaced: Vec::new(),
            unwanted: Vec::new(),
            must_wait: false,
        }
    }

    /// Whether the user has been told, since the app started, about changes that were left behind.
    /// This is `None` until the app has looked for them.
    pub fn has_news(&self) -> Option<bool> {
        self.has_news
    }

    /// Makes the store do `work`, if it is not busy.
    fn start(&mut self, work: Work) {
        if let Some(mut store) = self.store.take() {
            self.work = Some(IoTaskPool::get().spawn(async move {
                let done = work.run(&mut store).await;
                (store, done)
            }));
        }
    }

    /// The store, once it has finished what it was doing. If `wait` is set, this waits for it.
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

    /// Whether the copy matches what is `unsaved`. If nothing is unsaved, there must be no copy.
    fn is_up_to_date(&self, unsaved: Option<&Draft>) -> bool {
        match (unsaved, &self.kept) {
            (Some(unsaved), Some(kept)) => unsaved.is(kept),
            (None, None) => self.timing.is_clear(),
            _ => false,
        }
    }

    /// Opens `copy`, which was left behind, as soon as possible, unless another one is already
    /// being restored.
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

    /// Removes `copy` from the list of those that were left behind.
    fn take_off(&mut self, copy: &Arc<CopyFolder>) {
        self.lost.retain(|lost| !Arc::ptr_eq(&lost.copy, copy));
    }

    /// Deletes `copy`, which was left behind, unless it is being restored.
    fn discard(&mut self, copy: Arc<CopyFolder>) {
        let wanted = self.wanted.as_ref();
        if !wanted.is_some_and(|wanted| Arc::ptr_eq(&wanted.copy, &copy)) {
            self.take_off(&copy);
            self.unwanted.push(copy);
        }
    }

    /// The same as [`Self::is_up_to_date`], for the current state of the open object. This is
    /// false if the object cannot be read yet.
    fn is_up_to_date_with(&self, drafts: &Drafts) -> bool {
        let unsaved = drafts.unsaved();
        unsaved.is_ok_and(|unsaved| self.is_up_to_date(unsaved.as_ref()))
    }

    fn take_in(&mut self, done: Done) {
        match done {
            Done::Found(Ok(lost)) => {
                self.has_news = Some(lost.iter().any(|lost| !lost.told));
                self.lost = lost;
            }
            Done::Found(Err(error)) => {
                self.has_news = Some(false);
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
                // It is not known what is there now, so write it again.
                self.kept = None;
                if self.timing.failed() {
                    error!("Could not keep a copy of unsaved changes: {error}");
                }
            }
        }
    }
}

/// Looks for copies that were left behind. This happens in the background, because they may be
/// large.
fn find_lost(mut recovery: ResMut<Recovery>) {
    recovery.start(Work::Find);
}

/// Tells the user about copies that were left behind, and restores and deletes those that the
/// user picks. This goes one step at a time, whenever the store is free.
fn tend(
    mut recovery: ResMut<Recovery>,
    mut drafts: Drafts,
    waiting: Waiting,
    mut answered: MessageReader<DraftAnswered>,
    mut notices: ResMut<Notices>,
    mut failures: MessageWriter<CommandFailed>,
) {
    let recovery = &mut *recovery;
    recovery.must_wait = waiting.is_waiting();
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
    // Do not do this right away, because the restored object is only the open one from the next
    // frame.
    if answer.is_none() && !recovery.replaced.is_empty() && recovery.is_up_to_date_with(&drafts) {
        recovery.unwanted.append(&mut recovery.replaced);
    }

    if let (Some(read), Some(wanted)) = (recovery.read.take(), &recovery.wanted) {
        match read {
            Ok(draft) => drafts.restore(draft, wanted.taken),
            Err(error) => {
                let place = wanted.copy.place();
                failures.write(CommandFailed(UserError::new(format!(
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

/// A notice about `new`, the copies that the user has not been told about yet, which says where
/// they are.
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

/// The menu of the copies that were left behind. Each can be restored or discarded. The menu is
/// greyed out if there are none, or no place to keep them. It is also greyed out while one is
/// being restored, and while the window is waiting for the user.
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

/// Keeps the copy the same as the object. It is written when the object has changed, and removed
/// once it is saved.
fn keep(mut recovery: ResMut<Recovery>, drafts: Drafts) {
    let recovery = &mut *recovery;
    if recovery.store(false).is_none() {
        return;
    }
    // Reading the object takes too long to do it in every frame.
    if !recovery.timing.is_due(true) && !recovery.timing.is_due(false) {
        return;
    }
    let taken = SystemTime::now();
    // While the object cannot be read, the changes in the copy may still be lost, so keep it.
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

/// Changes how often to look for changes, so that tests can delay the next time.
#[cfg(test)]
pub fn look_every(world: &mut World, every: Duration) {
    world.resource_mut::<Recovery>().timing.set_every(every);
}

/// Whether there is nothing to do until something changes. Tests wait for this.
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

/// Removes the copy when the app is closed normally, because this asks about unsaved changes
/// first. If the app is stopped in another way, such as from its terminal, the copy remains.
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

/// How long ago `then` was, in words.
fn ago(then: SystemTime) -> String {
    // The clock may have been set back in the meantime.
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

    /// What was opened is removed from the list, so it must be the copy that was asked for.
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
                    model_unit: None,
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
