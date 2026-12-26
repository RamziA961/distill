//! The copies of unsaved changes: this app's, and those that others left behind. Each is a
//! folder with the object in it, its mesh apart, so a change writes the rest and not the mesh.
//! It is held for as long as the app runs, however it ends, which tells a copy left behind from
//! one in use. Where the folders are is the [`Place`]'s.

use std::{io, path::PathBuf, sync::Arc, time::Duration};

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
/// There, and empty, once the user has been told of a copy left behind.
const TOLD: &str = "told";

/// How long a copy left behind is kept.
const KEPT_FOR: Duration = Duration::from_hours(7 * 24);

/// Where the app keeps its copy.
pub struct Store {
    place: Place,
    /// This app's, while it has one.
    copy: Option<CopyFolder>,
    /// Those no longer wanted. Nothing more is written to them: only part of one may be left,
    /// and no longer held.
    unwanted: Vec<Arc<CopyFolder>>,
}

/// A folder with a copy, no other app's while this is held.
pub struct CopyFolder {
    folder: Folder,
    /// What the mesh in it was written from, or read as.
    source: Option<SourceFile>,
}

/// A copy that an app no longer running left behind. It is held until this is dropped, so no
/// other app finds it.
pub struct Lost {
    /// What its object is called, unless it cannot be read, as when it is damaged or a newer
    /// app's.
    pub name: Option<String>,
    /// Whether the file it was saved in has been written since, and so may hold newer work.
    pub saved_since: bool,
    /// When the changes were as they are in it.
    pub taken: SystemTime,
    /// Whether the user has been told of it.
    pub told: bool,
    pub copy: Arc<CopyFolder>,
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
        self.unwanted.extend(self.copy.take().map(Arc::new));
        self.clear().await
    }

    /// Removes `copies`, which were left behind and are not wanted, as [`Self::forget`] does.
    pub async fn discard(&mut self, copies: Vec<Arc<CopyFolder>>) -> io::Result<()> {
        self.unwanted.extend(copies);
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

    /// What apps left behind, the newest first. Copies they had not finished, with nothing to
    /// restore, are removed, and so are those from long ago.
    pub async fn left_behind(&self) -> io::Result<Vec<Lost>> {
        let mut left = Vec::new();
        for name in self.place.names().await? {
            match self.look_in(&name).await {
                Ok(lost) => left.extend(lost),
                Err(error) => warn!("Could not look for a copy in {name}: {error}"),
            }
        }
        left.sort_by_key(|lost| std::cmp::Reverse(lost.taken));
        Ok(left)
    }

    /// The copy in the folder `name`, unless its app is running.
    async fn look_in(&self, name: &str) -> io::Result<Option<Lost>> {
        let Some(folder) = self.place.hold(name).await? else {
            return Ok(None);
        };
        let copy = CopyFolder {
            folder,
            source: None,
        };
        let text = match copy.folder.read(DRAFT).await {
            Ok(None) => return copy.remove().await.map(|()| None),
            Ok(Some(text)) => serde_json::from_slice::<DraftText>(&text).ok(),
            Err(_) => None,
        };
        let taken = match &text {
            Some(text) => text.taken,
            None => made(name).unwrap_or_else(SystemTime::now),
        };
        // The clock may have been set back since.
        if SystemTime::now().duration_since(taken).unwrap_or_default() > KEPT_FOR {
            return copy.remove().await.map(|()| None);
        }
        Ok(Some(Lost {
            saved_since: text.as_ref().is_some_and(DraftText::is_saved_since),
            name: text.map(|text| text.name),
            taken,
            told: copy.folder.read(TOLD).await?.is_some(),
            copy: Arc::new(copy),
        }))
    }
}

impl DraftText {
    /// Whether the file the object was saved in has been written since.
    fn is_saved_since(&self) -> bool {
        (self.path.as_deref())
            .and_then(|path| written(path.as_ref()))
            .is_some_and(|saved| saved > self.taken)
    }
}

/// When the folder `name` was made, which is what it is called.
fn made(name: &str) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_nanos(name.parse().ok()?))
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

    /// The draft in it, without where it is saved if that was written since: restored and
    /// saved, it would write over newer work.
    pub async fn read(&self) -> Result<Draft, ObjectFileError> {
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let text = self.folder.read(DRAFT).await?.ok_or_else(missing)?;
        let text: DraftText = serde_json::from_slice(&text).map_err(io::Error::from)?;
        let mesh = self.folder.read(MESH).await?;
        let file = ObjectFile::from_parts(&text.object, |_| mesh.ok_or_else(|| missing().into()))?;
        let saved_since = text.is_saved_since();
        Ok(Draft {
            name: text.name,
            path: text.path.map(PathBuf::from).filter(|_| !saved_since),
            file,
        })
    }

    /// Notes that the user has been told of it.
    pub async fn tell(&self) -> io::Result<()> {
        self.folder.write(TOLD, b"").await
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

    /// What apps no longer running left in `root`.
    fn left_in(root: &Path) -> Vec<Lost> {
        block_on(store_in(root).left_behind()).unwrap()
    }

    /// The draft in the only copy left in `root`.
    fn draft_in(root: &Path) -> Draft {
        let left = left_in(root);
        assert_eq!(left.len(), 1);
        block_on(left[0].copy.read()).unwrap()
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
        assert!(left_in(&root).is_empty(), "it is running");

        // As the system does for an app that ends in any way.
        drop(store);
        let left = left_in(&root);
        assert_eq!(left[0].name.as_deref(), Some("cow.distill"));
        assert!(left_in(&root).is_empty(), "it is held");
        drop(left);
        assert_eq!(parts(&draft_in(&root)), parts(&kept));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The app may next start in another folder, where the same path is another file.
    #[test]
    fn where_it_is_saved_is_kept_in_full() {
        let root = root("path");
        let mut draft = draft(mesh(1), "a");
        draft.path = Some("models/cow.distill".into());
        block_on(store_in(&root).keep(&draft, SystemTime::now())).unwrap();
        let here = std::env::current_dir().unwrap();
        assert_eq!(draft_in(&root).path, Some(here.join("models/cow.distill")));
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
        let lost = left_in(&root).remove(0);
        block_on(store_in(&root).discard(vec![lost.copy])).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_copy_told_of_is_still_there_and_known_to_be() {
        let root = root("told");
        block_on(store_in(&root).keep(&draft(mesh(1), "a"), SystemTime::now())).unwrap();
        let lost = left_in(&root).remove(0);
        assert!(!lost.told);
        block_on(lost.copy.tell()).unwrap();
        drop(lost);
        assert!(left_in(&root)[0].told);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Whether or not it can be read, so none is there for ever.
    #[test]
    fn a_copy_goes_after_a_while() {
        let root = root("old");
        let ago = |ago: Duration| SystemTime::now() - ago;
        let day = Duration::from_hours(24);
        for (days, left) in [(6, 1), (8, 0)] {
            block_on(store_in(&root).keep(&draft(mesh(1), "a"), ago(days * day))).unwrap();
            let made = ago(days * day).duration_since(UNIX_EPOCH).unwrap();
            let unreadable = root.join(made.as_nanos().to_string());
            std::fs::create_dir_all(&unreadable).unwrap();
            std::fs::write(unreadable.join(DRAFT), "{").unwrap();
            assert_eq!(left_in(&root).len(), 2 * left, "{days} days");
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2 * left);
            std::fs::remove_dir_all(&root).unwrap();
            std::fs::create_dir_all(&root).unwrap();
        }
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
        let (whole, mut broken): (Vec<_>, Vec<_>) =
            (left_in(&root).into_iter()).partition(|lost| lost.name.is_some());
        assert_eq!((whole.len(), broken.len()), (1, 1));
        let broken = broken.remove(0).copy;
        assert_eq!(broken.folder.path(), one.path());
        assert!(block_on(broken.read()).is_err());
        block_on(store_in(&root).discard(vec![broken])).unwrap();
        assert!(!one.path().exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// There may be work in it, so it is not passed over.
    #[test]
    fn a_copy_whose_file_cannot_be_read_at_all_is_told_of() {
        let root = root("no-read");
        // A folder in its file's place cannot be read as a file.
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let name = now.as_nanos().to_string();
        std::fs::create_dir_all(root.join(name).join(DRAFT)).unwrap();
        let left = left_in(&root);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, None);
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
        assert!(left_in(&root).is_empty());
        assert!(folder.join(MESH).exists(), "it is running");
        drop(store);
        assert!(left_in(&root).is_empty());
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
        assert!(!left_in(&root)[0].saved_since);
        assert_eq!(draft_in(&root).path.as_ref(), Some(&saved));

        let later = SystemTime::now() + Duration::from_secs(60);
        let file = File::options().write(true).open(&saved).unwrap();
        file.set_modified(later).unwrap();
        assert!(left_in(&root)[0].saved_since);
        assert_eq!(draft_in(&root).path, None);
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
        let found = draft_in(&root);
        assert_eq!(found.path, None);
        assert_eq!(found.file, draft.file);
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
        assert!(left_in(&root)[0].saved_since);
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
