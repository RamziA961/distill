//! The copies of unsaved changes: this app's, and those that others left behind. Each is a
//! folder with the object in it, its mesh apart, so a change writes the rest and not the mesh.
//! It is held for as long as the app runs, however it ends, which tells a copy left behind from
//! one in use. Where the folders are is the [`Place`]'s.

use std::{io, path::PathBuf, time::Duration};

use bevy::log::warn;
use distill_core::object::{ObjectFile, ObjectFileError, SourceFile};
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};

use super::place::{Folder, Place, in_full, written};
use crate::object::Draft;

/// The files in a copy's folder: all of a [`Draft`] but its mesh, and that. The first is
/// written last and whole, so there is a copy just when it is there.
const DRAFT: &str = "draft.json";
const MESH: &str = "mesh.glb";

/// Where the app keeps its copy.
pub struct Store {
    place: Place,
    /// This app's, while it has one.
    copy: Option<CopyFolder>,
    /// Those no longer wanted. Nothing more is written to them: only part of one may be left,
    /// and no longer held.
    unwanted: Vec<CopyFolder>,
}

/// A folder with a copy, no other app's while this is held.
pub struct CopyFolder {
    folder: Folder,
    /// What the mesh in it was written from, or read as.
    source: Option<SourceFile>,
}

/// A copy an app left behind.
pub struct Lost {
    /// Without where it is saved, if [`Self::saved_since`].
    pub draft: Draft,
    /// Whether the file it was saved in has been written since, and so may hold newer work.
    pub saved_since: bool,
    /// How long ago the changes were as they are in it.
    pub age: Duration,
    pub copy: CopyFolder,
}

/// A copy an app left behind that cannot be read, as when it is damaged or a newer app's.
pub struct Unreadable {
    pub error: ObjectFileError,
    pub copy: CopyFolder,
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

impl Store {
    pub fn new(place: Place) -> Self {
        Self {
            place,
            copy: None,
            unwanted: Vec::new(),
        }
    }

    /// Keeps a copy of `draft`, as the object was when it was `taken`, in place of the last.
    /// Stopped at any moment, it leaves the last, the new or, if what they start from differs,
    /// neither.
    pub async fn keep(&mut self, draft: &Draft, taken: SystemTime) -> io::Result<()> {
        let copy = match &mut self.copy {
            Some(copy) => copy,
            none => none.insert(CopyFolder::create(&self.place).await?),
        };
        copy.write(draft, taken).await?;
        // Should one still not go, there is a copy all the same.
        _ = self.clear().await;
        Ok(())
    }

    /// Removes the copy, as there is nothing to lose. One that cannot be is tried again the
    /// next time, or as another is kept.
    pub async fn forget(&mut self) -> io::Result<()> {
        self.unwanted.extend(self.copy.take());
        self.clear().await
    }

    /// Removes `copy`, which was left behind and is not wanted, as [`Self::forget`] does.
    pub async fn discard(&mut self, copy: CopyFolder) -> io::Result<()> {
        self.unwanted.push(copy);
        self.clear().await
    }

    /// Removes the copies no longer wanted.
    async fn clear(&mut self) -> io::Result<()> {
        let mut done = Ok(());
        for copy in std::mem::take(&mut self.unwanted) {
            if let Err(error) = copy.remove().await {
                done = Err(error);
                self.unwanted.push(copy);
            }
        }
        done
    }

    /// Takes up `lost` as this app's copy, of which it must have none: it is never without
    /// one.
    pub fn adopt(&mut self, lost: Lost) {
        self.copy = Some(lost.copy);
    }

    /// What apps left behind. Copies they had not finished, with nothing to restore, are
    /// removed.
    pub async fn left_behind(&self) -> io::Result<LeftBehind> {
        let mut left = LeftBehind::default();
        for name in self.place.names().await? {
            if let Err(error) = left.take_in(&self.place, &name).await {
                warn!("Could not look for a copy in {name}: {error}");
            }
        }
        left.lost.sort_by_key(|lost| lost.age);
        Ok(left)
    }
}

impl LeftBehind {
    /// Adds what is in the folder `name`, unless its app is running.
    async fn take_in(&mut self, place: &Place, name: &str) -> io::Result<()> {
        let Some(folder) = place.hold(name).await? else {
            return Ok(());
        };
        let mut copy = CopyFolder {
            folder,
            source: None,
        };
        let read = match copy.folder.read(DRAFT).await {
            Ok(None) => return copy.remove().await,
            Ok(Some(text)) => copy.read(&text).await,
            Err(error) => Err(error.into()),
        };
        match read {
            Ok((draft, saved_since, age)) => {
                copy.source = Some(draft.file.source.clone());
                self.lost.push(Lost {
                    draft,
                    saved_since,
                    age,
                    copy,
                });
            }
            Err(error) => self.unreadable.push(Unreadable { error, copy }),
        }
        Ok(())
    }
}

impl CopyFolder {
    async fn create(place: &Place) -> io::Result<Self> {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = since.unwrap_or_default().as_nanos();
        // Should another app make one at the same moment, this fails and is tried again.
        Ok(Self {
            folder: place.create(&now.to_string()).await?,
            source: None,
        })
    }

    /// Where it is, as the user is told it.
    pub fn place(&self) -> String {
        self.folder.place()
    }

    /// The draft in it, where [`DRAFT`] holds `text`, whether its object was saved since, and
    /// how long ago it was taken.
    async fn read(&self, text: &[u8]) -> Result<(Draft, bool, Duration), ObjectFileError> {
        let DraftText {
            name,
            path,
            taken,
            object,
        } = serde_json::from_slice(text).map_err(io::Error::from)?;
        let mesh = self.folder.read(MESH).await?;
        let file = ObjectFile::from_parts(&object, |_| {
            mesh.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound).into())
        })?;
        let path = path.map(PathBuf::from);
        let saved_since = (path.as_deref())
            .and_then(written)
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

    async fn write(&mut self, draft: &Draft, taken: SystemTime) -> io::Result<()> {
        let source = &draft.file.source;
        if !self.source.as_ref().is_some_and(|last| last.is(source)) {
            // So the last steps are never found with the new mesh.
            self.source = None;
            self.folder.remove_file(DRAFT).await?;
            if let SourceFile::Mesh(mesh) = source {
                let mut glb = Vec::new();
                mesh.write_glb(&mut glb)?;
                self.folder.write(MESH, &glb).await?;
            }
            self.source = Some(source.clone());
        }
        // One that is not text is left out: the changes matter more than where they were saved.
        let path = (draft.path.as_deref())
            .and_then(|path| in_full(path).ok()?.into_os_string().into_string().ok());
        let text = serde_json::to_vec(&DraftText {
            name: draft.name.clone(),
            path,
            taken,
            object: draft.file.text(),
        })?;
        self.folder.write(DRAFT, &text).await
    }

    /// Removes it. If that fails it can be tried again.
    async fn remove(&self) -> io::Result<()> {
        // First, so that one only half removed is no copy.
        self.folder.remove_file(DRAFT).await?;
        self.folder.remove().await
    }
}

#[cfg(test)]
mod tests {
    use std::{fs::File, path::Path, sync::Arc};

    use bevy::tasks::block_on;
    use distill_core::{TriangleMesh, WorkBox, object::StepFile};

    use super::*;

    /// A new empty folder for one test's copies.
    fn root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("distill-copies-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        root
    }

    fn store_in(root: &Path) -> Store {
        Store::new(Place::in_folder(root.to_path_buf()))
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
        let mut store = store_in(&root);
        block_on(store.keep(&draft(mesh(2), "a"), SystemTime::now())).unwrap();
        block_on(store.keep(&kept, SystemTime::now())).unwrap();
        assert!(
            block_on(store_in(&root).left_behind())
                .unwrap()
                .lost
                .is_empty(),
            "it is running"
        );

        // As the system does for an app that ends in any way.
        drop(store);
        let lost = block_on(store_in(&root).left_behind()).unwrap().lost;
        assert_eq!(lost.len(), 1);
        assert_eq!(parts(&lost[0].draft), parts(&kept));
        assert!(
            block_on(store_in(&root).left_behind())
                .unwrap()
                .lost
                .is_empty(),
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
        block_on(store_in(&root).keep(&draft, SystemTime::now())).unwrap();
        let lost = block_on(store_in(&root).left_behind()).unwrap().lost;
        let here = std::env::current_dir().unwrap();
        assert_eq!(lost[0].draft.path, Some(here.join("models/cow.distill")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_change_to_the_steps_does_not_write_the_mesh_again() {
        let root = root("once");
        let source = mesh(1);
        let mut store = store_in(&root);
        block_on(store.keep(&draft(source.clone(), "a"), SystemTime::now())).unwrap();
        let file = store.copy.as_ref().unwrap().folder.path().join(MESH);
        std::fs::write(&file, "as it was").unwrap();
        block_on(store.keep(&draft(source, "b"), SystemTime::now())).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"as it was");
        block_on(store.keep(&draft(mesh(2), "b"), SystemTime::now())).unwrap();
        assert_ne!(std::fs::read(&file).unwrap(), b"as it was");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nothing_is_left_once_it_is_forgotten() {
        let root = root("forgotten");
        let mut store = store_in(&root);
        block_on(store.forget()).unwrap();
        let blank = SourceFile::Blank(WorkBox::default());
        block_on(store.keep(&draft(blank.clone(), "a"), SystemTime::now())).unwrap();
        block_on(store.forget()).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);

        block_on(store.keep(&draft(blank, "b"), SystemTime::now())).unwrap();
        drop(store);
        let lost = block_on(store_in(&root).left_behind())
            .unwrap()
            .lost
            .remove(0);
        block_on(store_in(&root).discard(lost.copy)).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A copy taken up goes on as this app's: it is never without one.
    #[test]
    fn a_copy_taken_up_is_kept_in_its_place() {
        let root = root("adopted");
        let mut store = store_in(&root);
        block_on(store.keep(&draft(mesh(1), "a"), SystemTime::now())).unwrap();
        drop(store);

        let mut store = store_in(&root);
        let lost = block_on(store.left_behind()).unwrap().lost.remove(0);
        let mut restored = lost.draft.clone();
        store.adopt(lost);
        restored.file.steps.clear();
        block_on(store.keep(&restored, SystemTime::now())).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        drop(store);
        let lost = block_on(store_in(&root).left_behind()).unwrap().lost;
        assert_eq!(parts(&lost[0].draft), parts(&restored));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_broken_copy_does_not_hide_a_whole_one() {
        let root = root("broken");
        for script in ["a", "b"] {
            block_on(store_in(&root).keep(&draft(mesh(1), script), SystemTime::now())).unwrap();
        }
        let one = std::fs::read_dir(&root).unwrap().next().unwrap().unwrap();
        std::fs::write(one.path().join(DRAFT), "{\"name\": ").unwrap();
        let mut left = block_on(store_in(&root).left_behind()).unwrap();
        assert_eq!(left.lost.len(), 1);
        let unreadable = left.unreadable.remove(0);
        assert_eq!(unreadable.copy.folder.path(), one.path());
        block_on(store_in(&root).discard(unreadable.copy)).unwrap();
        assert!(!one.path().exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// There may be work in it, so it is not passed over.
    #[test]
    fn a_copy_whose_file_cannot_be_read_at_all_is_told_of() {
        let root = root("no-read");
        // A folder in its file's place cannot be read as a file.
        std::fs::create_dir_all(root.join("1").join(DRAFT)).unwrap();
        let left = block_on(store_in(&root).left_behind()).unwrap();
        assert!(left.lost.is_empty());
        assert_eq!(left.unreadable.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// There is nothing in it to restore, and its mesh may be large.
    #[test]
    fn an_unfinished_copy_is_removed_unless_its_app_is_running() {
        let root = root("unfinished");
        let mut store = store_in(&root);
        block_on(store.keep(&draft(mesh(1), "a"), SystemTime::now())).unwrap();
        let folder = store.copy.as_ref().unwrap().folder.path().to_path_buf();
        std::fs::remove_file(folder.join(DRAFT)).unwrap();
        let look = || block_on(store_in(&root).left_behind()).unwrap();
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
        block_on(store_in(&root).keep(&draft, SystemTime::now())).unwrap();
        let lost = || {
            block_on(store_in(&root).left_behind())
                .unwrap()
                .lost
                .remove(0)
        };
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
        block_on(store_in(&root).keep(&draft, SystemTime::now())).unwrap();
        let lost = block_on(store_in(&root).left_behind()).unwrap().lost;
        assert_eq!(lost[0].draft.path, None);
        assert_eq!(lost[0].draft.file, draft.file);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// One that cannot be removed is still the app's, so it is not offered as lost, and goes
    /// when it can be.
    #[test]
    fn a_copy_that_cannot_be_removed_is_tried_again() {
        let root = root("stuck");
        let mut store = store_in(&root);
        block_on(store.keep(&draft(mesh(1), "a"), SystemTime::now())).unwrap();
        // A folder in its file's place cannot be removed as a file.
        let file = store.copy.as_ref().unwrap().folder.path().join(DRAFT);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        block_on(store.forget()).unwrap_err();
        block_on(store.forget()).unwrap_err();
        std::fs::remove_dir(&file).unwrap();
        block_on(store.forget()).unwrap();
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
        block_on(store_in(&root).keep(&draft, taken)).unwrap();
        assert!(block_on(store_in(&root).left_behind()).unwrap().lost[0].saved_since);
        std::fs::remove_file(saved).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// It may be only partly there, and no longer held.
    #[test]
    fn nothing_is_written_to_a_copy_that_could_not_be_removed() {
        let root = root("half");
        let mut store = store_in(&root);
        block_on(store.keep(&draft(mesh(1), "a"), SystemTime::now())).unwrap();
        let half = store.copy.as_ref().unwrap().folder.path().to_path_buf();
        std::fs::remove_file(half.join(DRAFT)).unwrap();
        std::fs::create_dir(half.join(DRAFT)).unwrap();
        block_on(store.forget()).unwrap_err();

        let kept = draft(mesh(1), "b");
        block_on(store.keep(&kept, SystemTime::now())).unwrap();
        assert_ne!(store.copy.as_ref().unwrap().folder.path(), half);

        // It goes as soon as it can, not once there is nothing more to lose.
        std::fs::remove_dir(half.join(DRAFT)).unwrap();
        block_on(store.keep(&draft(mesh(1), "c"), SystemTime::now())).unwrap();
        assert!(!half.exists());
        block_on(store.forget()).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}
