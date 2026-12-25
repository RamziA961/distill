//! Recovery copies on disk: a folder for each running app with changes to lose, in one folder
//! for them all. In it is the object, its mesh apart, so a change writes the rest and not the
//! mesh; and a file the app holds locked for as long as it runs, however it ends, which tells a copy
//! left behind from one in use.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use distill_core::object::{ObjectFile, ObjectFileError, SourceFile};
use serde::{Deserialize, Serialize};

use crate::{files, object::Draft};

/// The files in a copy's folder: all of a [`Draft`] but its mesh, that, and the one held locked.
/// The first is written last and whole, so there is a copy just when it is there.
const DRAFT: &str = "draft.json";
const MESH: &str = "mesh.glb";
const LOCK: &str = "lock";

/// Where the app keeps its copy.
pub struct Store {
    /// The folder of every app's copies.
    root: PathBuf,
    /// This app's, while it has one.
    copy: Option<CopyFolder>,
    /// Those no longer wanted. Nothing more is written to them: only part of one may be left,
    /// and no longer held.
    unwanted: Vec<CopyFolder>,
}

/// A folder with a copy, no other app's while this is held.
struct CopyFolder {
    folder: PathBuf,
    /// What the mesh in it was written from, or read as.
    source: Option<SourceFile>,
    _lock: File,
}

/// A copy an app left behind.
pub struct Lost {
    /// Without where it is saved, if [`Self::saved_since`].
    pub draft: Draft,
    /// Whether the file it was saved in has been written since, and so may hold newer work.
    pub saved_since: bool,
    /// How long ago the changes were as they are in it.
    pub age: Duration,
    copy: CopyFolder,
}

/// A copy an app left behind that cannot be read, as when it is damaged or a newer app's.
pub struct Unreadable {
    pub error: ObjectFileError,
    copy: CopyFolder,
}

/// What apps no longer running left. Each is held until it is dropped, so no other app finds
/// it.
#[derive(Default)]
pub struct LeftBehind {
    /// The newest first.
    pub lost: Vec<Lost>,
    pub unreadable: Vec<Unreadable>,
}

#[derive(Serialize, Deserialize)]
struct DraftText {
    name: String,
    path: Option<String>,
    /// When the object was like this: before the copy was written, which may take a while.
    taken: SystemTime,
    object: String,
}

/// The user's folder for copies, if the platform has a place for it.
pub fn users_folder() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("distill/recovery"))
}

impl Store {
    /// The store in the folder `root`, made when it is first needed.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            copy: None,
            unwanted: Vec::new(),
        }
    }

    /// Keeps a copy of `draft`, as the object was when it was `taken`, in place of the last. Stopped at any moment, it leaves the last,
    /// the new or, if what they start from differs, neither.
    pub fn keep(&mut self, draft: &Draft, taken: SystemTime) -> io::Result<()> {
        let copy = match &mut self.copy {
            Some(copy) => copy,
            none => none.insert(CopyFolder::create(&self.root)?),
        };
        copy.write(draft, taken)?;
        // Should one still not go, there is a copy all the same.
        _ = self.clear();
        Ok(())
    }

    /// Removes the copy, as there is nothing to lose. One that cannot be is tried again the
    /// next time, or as another is kept.
    pub fn forget(&mut self) -> io::Result<()> {
        self.unwanted.extend(self.copy.take());
        self.clear()
    }

    /// Removes the copies no longer wanted.
    fn clear(&mut self) -> io::Result<()> {
        let mut done = Ok(());
        self.unwanted.retain(|copy| match copy.remove() {
            Ok(()) => false,
            Err(error) => {
                done = Err(error);
                true
            }
        });
        done
    }

    /// What apps left behind. Copies they had not finished, with nothing to restore, are
    /// removed.
    pub fn left_behind(&self) -> LeftBehind {
        let mut left = LeftBehind::default();
        let Ok(folders) = std::fs::read_dir(&self.root) else {
            // There is none before the first copy.
            return left;
        };
        for folder in folders.flatten() {
            let folder = folder.path();
            if let Err(error) = left.take_in(&folder) {
                bevy::log::warn!("Could not look for a copy in {}: {error}", folder.display());
            }
        }
        left.lost.sort_by_key(|lost| lost.age);
        left
    }

    /// Takes up `lost` as this app's copy, of which it must have none: it is never without
    /// one.
    pub fn adopt(&mut self, lost: Lost) {
        self.copy = Some(lost.copy);
    }
}

impl LeftBehind {
    /// Adds what is in `folder`, unless its app is running.
    fn take_in(&mut self, folder: &Path) -> io::Result<()> {
        let Some(lock) = lock(folder)? else {
            return Ok(());
        };
        let copy = CopyFolder {
            folder: folder.to_path_buf(),
            source: None,
            _lock: lock,
        };
        if !folder.join(DRAFT).try_exists()? {
            return copy.remove();
        }
        match Lost::read(copy) {
            Ok(lost) => self.lost.push(lost),
            Err(unreadable) => self.unreadable.push(*unreadable),
        }
        Ok(())
    }
}

impl Unreadable {
    pub fn folder(&self) -> &Path {
        &self.copy.folder
    }

    /// Removes it, as it is not wanted.
    pub fn discard(self) -> io::Result<()> {
        self.copy.remove()
    }
}

impl Lost {
    fn read(mut copy: CopyFolder) -> Result<Self, Box<Unreadable>> {
        match copy.read() {
            Ok((draft, saved_since, age)) => {
                copy.source = Some(draft.file.source.clone());
                Ok(Self {
                    draft,
                    saved_since,
                    age,
                    copy,
                })
            }
            Err(error) => Err(Box::new(Unreadable { error, copy })),
        }
    }

    /// Removes it, as it is not wanted.
    pub fn discard(self) -> io::Result<()> {
        self.copy.remove()
    }
}

impl CopyFolder {
    /// The draft in it, whether its object was saved since, and how long ago it was written.
    fn read(&self) -> Result<(Draft, bool, Duration), ObjectFileError> {
        let folder = &self.folder;
        let draft = folder.join(DRAFT);
        let text = std::fs::read(&draft)?;
        let DraftText {
            name,
            path,
            taken,
            object,
        } = serde_json::from_slice(&text).map_err(io::Error::from)?;
        let file = ObjectFile::from_parts(&object, |_| Ok(std::fs::read(folder.join(MESH))?))?;
        let path = path.map(PathBuf::from);
        let saved_since = (path.as_ref())
            .and_then(|path| std::fs::metadata(path).ok()?.modified().ok())
            .is_some_and(|saved| saved > taken);
        let draft = Draft {
            name,
            path: path.filter(|_| !saved_since),
            file,
        };
        // The clock may have been set back since.
        let age = SystemTime::now().duration_since(taken).unwrap_or_default();
        Ok((draft, saved_since, age))
    }

    fn create(root: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(root)?;
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = since.unwrap_or_default().as_nanos();
        let folder = root.join(format!("{now}-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        let lock = lock(&folder)
            .and_then(|lock| lock.ok_or_else(|| io::Error::other("another app holds it")))
            // Or each try would leave one more.
            .inspect_err(|_| _ = std::fs::remove_dir_all(&folder))?;
        // Another app starting may have found it before it was locked, and removed it. The next
        // try makes another.
        if !folder.join(LOCK).try_exists()? {
            return Err(io::Error::other("another app removed it"));
        }
        Ok(Self {
            folder,
            source: None,
            _lock: lock,
        })
    }

    fn write(&mut self, draft: &Draft, taken: SystemTime) -> io::Result<()> {
        let source = &draft.file.source;
        if !self.source.as_ref().is_some_and(|last| last.is(source)) {
            // So the last steps are never found with the new mesh.
            self.source = None;
            remove_file(&self.folder.join(DRAFT))?;
            if let SourceFile::Mesh(mesh) = source {
                let mut glb = Vec::new();
                mesh.write_glb(&mut glb)?;
                files::replace(&self.folder.join(MESH), &glb)?;
            }
            self.source = Some(source.clone());
        }
        // In full, as the app may next start in another folder. One that is not text is left
        // out: the changes matter more than where they were saved.
        let path = (draft.path.as_ref()).and_then(|path| {
            std::path::absolute(path)
                .ok()?
                .into_os_string()
                .into_string()
                .ok()
        });
        let text = serde_json::to_vec(&DraftText {
            name: draft.name.clone(),
            path,
            taken,
            object: draft.file.text(),
        })?;
        files::replace(&self.folder.join(DRAFT), &text)
    }

    /// Removes the folder. If that fails it can be tried again.
    fn remove(&self) -> io::Result<()> {
        // First, so that one only half removed is no copy.
        remove_file(&self.folder.join(DRAFT))?;
        match std::fs::remove_dir_all(&self.folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Holds `folder` for this app until what it gives is dropped, or gives `None` if another
/// does.
fn lock(folder: &Path) -> io::Result<Option<File>> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

/// Removes the file at `path`, if there is one.
fn remove_file(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use distill_core::{TriangleMesh, WorkBox, object::StepFile};

    use super::*;

    /// A new empty folder for one test's copies.
    fn root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("distill-copies-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        root
    }

    fn mesh(size: u32) -> SourceFile {
        let obj = format!("v 0 0 0\nv {size} 0 0\nv 0 1 0\nf 1 2 3\n");
        SourceFile::Mesh(Arc::new(TriangleMesh::read_obj(&obj).unwrap()))
    }

    fn draft(source: SourceFile, script: &str) -> Draft {
        Draft {
            name: "cow.distill".into(),
            path: Some(std::path::absolute("models/cow.distill").unwrap()),
            file: ObjectFile {
                steps: vec![StepFile::of_script(None, script)],
                source,
            },
        }
    }

    /// What `lost` has of its draft, to compare.
    fn parts(draft: &Draft) -> (&str, Option<&Path>, &ObjectFile) {
        (&draft.name, draft.path.as_deref(), &draft.file)
    }

    #[test]
    fn a_copy_is_found_once_its_app_is_gone() {
        let root = root("found");
        let kept = draft(mesh(1), "b");
        let mut store = Store::new(root.clone());
        store.keep(&draft(mesh(2), "a"), SystemTime::now()).unwrap();
        store.keep(&kept, SystemTime::now()).unwrap();
        assert!(
            Store::new(root.clone()).left_behind().lost.is_empty(),
            "it is running"
        );

        // As the system does for an app that ends in any way.
        drop(store);
        let lost = Store::new(root.clone()).left_behind().lost;
        assert_eq!(lost.len(), 1);
        assert_eq!(parts(&lost[0].draft), parts(&kept));
        assert!(
            Store::new(root.clone()).left_behind().lost.is_empty(),
            "it is held"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The app may next start in another folder, where the same path is another file.
    #[test]
    fn where_it_is_saved_is_kept_in_full() {
        let root = root("path");
        let mut draft = draft(mesh(1), "a");
        draft.path = Some("models/cow.distill".into());
        Store::new(root.clone())
            .keep(&draft, SystemTime::now())
            .unwrap();
        let lost = Store::new(root.clone()).left_behind().lost;
        let here = std::env::current_dir().unwrap();
        assert_eq!(lost[0].draft.path, Some(here.join("models/cow.distill")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_change_to_the_steps_does_not_write_the_mesh_again() {
        let root = root("once");
        let source = mesh(1);
        let mut store = Store::new(root.clone());
        store
            .keep(&draft(source.clone(), "a"), SystemTime::now())
            .unwrap();
        let file = store.copy.as_ref().unwrap().folder.join(MESH);
        std::fs::write(&file, "as it was").unwrap();
        store.keep(&draft(source, "b"), SystemTime::now()).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"as it was");
        store.keep(&draft(mesh(2), "b"), SystemTime::now()).unwrap();
        assert_ne!(std::fs::read(&file).unwrap(), b"as it was");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nothing_is_left_once_it_is_forgotten() {
        let root = root("forgotten");
        let mut store = Store::new(root.clone());
        store.forget().unwrap();
        let blank = SourceFile::Blank(WorkBox::default());
        store
            .keep(&draft(blank.clone(), "a"), SystemTime::now())
            .unwrap();
        store.forget().unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);

        store.keep(&draft(blank, "b"), SystemTime::now()).unwrap();
        drop(store);
        let lost = Store::new(root.clone()).left_behind().lost.remove(0);
        lost.discard().unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A copy taken up goes on as this app's: it is never without one.
    #[test]
    fn a_copy_taken_up_is_kept_in_its_place() {
        let root = root("adopted");
        let mut store = Store::new(root.clone());
        store.keep(&draft(mesh(1), "a"), SystemTime::now()).unwrap();
        drop(store);

        let mut store = Store::new(root.clone());
        let lost = store.left_behind().lost.remove(0);
        let mut restored = lost.draft.clone();
        store.adopt(lost);
        restored.file.steps.clear();
        store.keep(&restored, SystemTime::now()).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        drop(store);
        let lost = Store::new(root.clone()).left_behind().lost;
        assert_eq!(parts(&lost[0].draft), parts(&restored));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_broken_copy_does_not_hide_a_whole_one() {
        let root = root("broken");
        for script in ["a", "b"] {
            Store::new(root.clone())
                .keep(&draft(mesh(1), script), SystemTime::now())
                .unwrap();
        }
        let one = std::fs::read_dir(&root).unwrap().next().unwrap().unwrap();
        std::fs::write(one.path().join(DRAFT), "{\"name\": ").unwrap();
        let mut left = Store::new(root.clone()).left_behind();
        assert_eq!(left.lost.len(), 1);
        let unreadable = left.unreadable.remove(0);
        assert_eq!(unreadable.folder(), one.path());
        unreadable.discard().unwrap();
        assert!(!one.path().exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// There is nothing in it to restore, and its mesh may be large.
    #[test]
    fn an_unfinished_copy_is_removed_unless_its_app_is_running() {
        let root = root("unfinished");
        let mut store = Store::new(root.clone());
        store.keep(&draft(mesh(1), "a"), SystemTime::now()).unwrap();
        let folder = store.copy.as_ref().unwrap().folder.clone();
        std::fs::remove_file(folder.join(DRAFT)).unwrap();
        let look = || Store::new(root.clone()).left_behind();
        assert!(look().lost.is_empty());
        assert!(folder.join(MESH).exists(), "it is running");
        drop(store);
        let left = look();
        assert!(left.lost.is_empty() && left.unreadable.is_empty());
        assert!(!folder.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Restored and saved, it would otherwise write over newer work.
    #[test]
    fn a_copy_of_an_object_saved_since_does_not_say_where() {
        let root = root("since");
        std::fs::create_dir_all(&root).unwrap();
        let saved = root.with_extension("distill");
        std::fs::write(&saved, "before").unwrap();
        let mut draft = draft(mesh(1), "a");
        draft.path = Some(saved.clone());
        Store::new(root.clone())
            .keep(&draft, SystemTime::now())
            .unwrap();
        let lost = || Store::new(root.clone()).left_behind().lost.remove(0);
        assert!(!lost().saved_since);
        assert_eq!(lost().draft.path.as_ref(), Some(&saved));

        let later = SystemTime::now() + Duration::from_secs(60);
        let file = File::options().write(true).open(&saved).unwrap();
        file.set_modified(later).unwrap();
        assert!(lost().saved_since);
        assert_eq!(lost().draft.path, None);
        std::fs::remove_file(saved).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_path_that_is_not_text_does_not_stop_a_copy() {
        use std::os::unix::ffi::OsStringExt;
        let root = root("not-text");
        let mut draft = draft(mesh(1), "a");
        draft.path = Some(std::ffi::OsString::from_vec(b"mod\xe8le.distill".into()).into());
        Store::new(root.clone())
            .keep(&draft, SystemTime::now())
            .unwrap();
        let lost = Store::new(root.clone()).left_behind().lost;
        assert_eq!(lost[0].draft.path, None);
        assert_eq!(lost[0].draft.file, draft.file);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// One that cannot be removed is still the app's, so it is not offered as lost, and goes
    /// when it can be.
    #[test]
    fn a_copy_that_cannot_be_removed_is_tried_again() {
        let root = root("stuck");
        let mut store = Store::new(root.clone());
        store.keep(&draft(mesh(1), "a"), SystemTime::now()).unwrap();
        // A folder in its file's place cannot be removed as a file.
        let file = store.copy.as_ref().unwrap().folder.join(DRAFT);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        store.forget().unwrap_err();
        store.forget().unwrap_err();
        std::fs::remove_dir(&file).unwrap();
        store.forget().unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A large mesh takes a while to write, and the object may be saved meanwhile.
    #[test]
    fn a_save_while_a_copy_is_written_is_newer_than_it() {
        let root = root("meanwhile");
        std::fs::create_dir_all(&root).unwrap();
        let saved = root.with_extension("distill");
        let mut draft = draft(mesh(1), "a");
        draft.path = Some(saved.clone());
        let taken = SystemTime::now() - Duration::from_secs(60);
        std::fs::write(&saved, "newer").unwrap();
        Store::new(root.clone()).keep(&draft, taken).unwrap();
        assert!(Store::new(root.clone()).left_behind().lost[0].saved_since);
        std::fs::remove_file(saved).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// It may be only partly there, and no longer held.
    #[test]
    fn nothing_is_written_to_a_copy_that_could_not_be_removed() {
        let root = root("half");
        let mut store = Store::new(root.clone());
        store.keep(&draft(mesh(1), "a"), SystemTime::now()).unwrap();
        let half = store.copy.as_ref().unwrap().folder.clone();
        std::fs::remove_file(half.join(DRAFT)).unwrap();
        std::fs::create_dir(half.join(DRAFT)).unwrap();
        store.forget().unwrap_err();

        let kept = draft(mesh(1), "b");
        store.keep(&kept, SystemTime::now()).unwrap();
        assert_ne!(store.copy.as_ref().unwrap().folder, half);

        // It goes as soon as it can, not once there is nothing more to lose.
        std::fs::remove_dir(half.join(DRAFT)).unwrap();
        store.keep(&draft(mesh(1), "c"), SystemTime::now()).unwrap();
        assert!(!half.exists());
        store.forget().unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}
