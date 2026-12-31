//! The copies of unsaved changes, both those of this app and those that others left behind.
//!
//! Each copy is a folder that contains the object. The mesh is in a separate file, so that a
//! change does not have to write it again. The app holds the folder for as long as it runs, and
//! releases it however it ends. This distinguishes a copy that was left behind from one that is
//! in use. Where the folders are is up to the [`Place`].

use std::{io, path::PathBuf, sync::Arc, time::Duration};

use bevy::log::warn;
use distill_core::object::{ObjectFile, ObjectFileError, SourceFile};
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};

use super::place::{Folder, Place, in_full};
use crate::{files::is_written_since, object::Draft};

/// The files in the folder of a copy. One has everything in a [`Draft`] except its mesh, and the
/// other has the mesh. The first is written last, and either completely or not at all, so there
/// is a copy exactly if this file exists.
const DRAFT: &str = "draft.json";
const MESH: &str = "mesh.glb";
/// An empty file that exists once the user has been told about a copy that was left behind.
const TOLD: &str = "told";

/// How many copies that were left behind are kept. These are the newest ones.
pub const MOST_KEPT: usize = 10;

/// Where the app keeps its copy.
pub struct Store {
    place: Place,
    /// This app's copy, while it has one.
    copy: Option<CopyFolder>,
    /// Copies that are not needed any more. Nothing more is written to them, because they may
    /// already be partly removed and not held any more.
    unwanted: Vec<Arc<CopyFolder>>,
}

/// A folder with a copy. While this exists, no other app can use the folder.
pub struct CopyFolder {
    folder: Folder,
    /// The mesh that was written to the folder or read from it.
    source: Option<SourceFile>,
}

/// A copy that was left behind by an app that is not running any more. It is held until this is
/// dropped, so that no other app finds it.
pub struct Lost {
    /// The name of the object. This is `None` if the copy cannot be read, because it is damaged
    /// or from a newer version of the app.
    pub name: Option<String>,
    /// Whether the file in which the object was saved has been written since, so that it may
    /// contain newer work.
    pub saved_since: bool,
    /// The time at which the object was in the state of the copy.
    pub taken: SystemTime,
    /// Whether the user has been told about the copy.
    pub told: bool,
    pub copy: Arc<CopyFolder>,
}

#[derive(Serialize, Deserialize)]
struct DraftText {
    name: String,
    path: Option<String>,
    /// The time at which the object was in this state. This is before the copy was written,
    /// which may take a while.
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

    /// Keeps a copy of `draft`, which is from the time `taken`, in place of the last copy. If
    /// the app stops partway, either the last copy or the new one remains. If the two start from
    /// different meshes, there may also be neither.
    pub async fn keep(&mut self, draft: &Draft, taken: SystemTime) -> io::Result<()> {
        let copy = match &mut self.copy {
            Some(copy) => copy,
            none => none.insert(CopyFolder::create(&self.place).await?),
        };
        copy.write(draft, taken).await?;
        // Even if one of them cannot be removed yet, the new copy exists.
        _ = self.clear().await;
        Ok(())
    }

    /// Removes the copy, because there is nothing to lose. If this fails, it is tried again the
    /// next time, or when another copy is kept.
    pub async fn forget(&mut self) -> io::Result<()> {
        self.unwanted.extend(self.copy.take().map(Arc::new));
        self.clear().await
    }

    /// Removes `copies`, which were left behind and are not wanted, in the same way as
    /// [`Self::forget`].
    pub async fn discard(&mut self, copies: Vec<Arc<CopyFolder>>) -> io::Result<()> {
        self.unwanted.extend(copies);
        self.clear().await
    }

    /// Removes the copies that are not needed any more.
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

    /// The copies that other apps left behind, newest first. Incomplete copies have nothing to
    /// restore, so they are removed. If there are more than [`MOST_KEPT`], the oldest ones are
    /// removed too, unless the user has not been told about them yet.
    pub async fn left_behind(&self) -> io::Result<Vec<Lost>> {
        let mut left = Vec::new();
        for name in self.place.names().await? {
            match self.look_in(&name).await {
                Ok(lost) => left.extend(lost),
                Err(error) => warn!("Could not look for a copy in {name}: {error}"),
            }
        }
        left.sort_by_key(|lost| std::cmp::Reverse(lost.taken));
        let past = left.split_off(left.len().min(MOST_KEPT));
        for lost in past {
            if !lost.told {
                left.push(lost);
            } else if let Err(error) = lost.copy.remove().await {
                warn!("Could not remove an old copy: {error}");
            }
        }
        Ok(left)
    }

    /// The copy in the folder `name`, unless its app is still running.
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
    /// Whether the file in which the object was saved has been written since.
    fn is_saved_since(&self) -> bool {
        let path = self.path.as_deref();
        path.is_some_and(|path| is_written_since(path.as_ref(), self.taken))
    }
}

/// The time at which the folder `name` was created, which is part of its name.
fn made(name: &str) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_nanos(name.parse().ok()?))
}

impl CopyFolder {
    async fn create(place: &Place) -> io::Result<Self> {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = since.unwrap_or_default().as_nanos();
        // If another app creates one at the same moment, this fails and is tried again.
        Ok(Self {
            folder: place.create(&now.to_string()).await?,
            source: None,
        })
    }

    /// Where the copy is, as text for the user.
    pub fn place(&self) -> String {
        self.folder.place()
    }

    /// The draft in the copy.
    pub async fn read(&self) -> Result<Draft, ObjectFileError> {
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let text = self.folder.read(DRAFT).await?.ok_or_else(missing)?;
        let text: DraftText = serde_json::from_slice(&text).map_err(io::Error::from)?;
        let mesh = self.folder.read(MESH).await?;
        let file = ObjectFile::from_parts(&text.object, |_| mesh.ok_or_else(|| missing().into()))?;
        Ok(Draft {
            name: text.name,
            path: text.path.map(PathBuf::from),
            file,
        })
    }

    /// Remembers that the user has been told about the copy.
    pub async fn tell(&self) -> io::Result<()> {
        self.folder.write(TOLD, b"").await
    }

    async fn write(&mut self, draft: &Draft, taken: SystemTime) -> io::Result<()> {
        let source = &draft.file.source;
        if !self.source.as_ref().is_some_and(|last| last.is(source)) {
            // This makes sure that the old steps are never found together with the new mesh.
            self.source = None;
            self.folder.remove_file(DRAFT).await?;
            if let SourceFile::Mesh(mesh) = source {
                let mut glb = Vec::new();
                mesh.write_glb(&mut glb)?;
                self.folder.write(MESH, &glb).await?;
            }
            self.source = Some(source.clone());
        }
        // If the path is not valid text, it is left out. The changes are more important than
        // where they were saved.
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

    /// Removes the copy. If this fails, it can be tried again.
    async fn remove(&self) -> io::Result<()> {
        // Remove this file first, so that a copy that is only partly removed does not count as
        // one.
        self.folder.remove_file(DRAFT).await?;
        self.folder.remove().await
    }
}

#[cfg(test)]
mod tests {
    use std::{fs::File, path::Path, sync::Arc};

    use bevy::tasks::block_on;
    use distill_core::{
        LengthUnit, ModelUnit, TriangleMesh, WorkBox,
        object::{PipelineFile, StepFile},
    };

    use super::*;

    /// A new empty folder for the copies of one test.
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

    /// The copies that were left in `root` by apps that are not running any more.
    fn left_in(root: &Path) -> Vec<Lost> {
        block_on(store_in(root).left_behind()).unwrap()
    }

    /// The draft in the only copy that was left in `root`.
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
                pipeline: PipelineFile {
                    steps: vec![StepFile::of_script(None, script)],
                    modules: [("sizes".into(), script.into())].into(),
                },
                source,
                model_unit: Some(ModelUnit::new(40.0, LengthUnit::Millimetres).unwrap()),
            },
        }
    }

    /// The parts of `draft`, for comparing.
    fn parts(draft: &Draft) -> (&str, Option<&Path>, &ObjectFile) {
        (&draft.name, draft.path.as_deref(), &draft.file)
    }

    /// Otherwise, a size that was set last would not be in the copy.
    #[test]
    fn a_draft_with_another_size_is_another_draft() {
        let kept = draft(mesh(1), "a");
        assert!(kept.is(&kept.clone()));
        let mut resized = kept.clone();
        resized.file.model_unit = None;
        assert!(!resized.is(&kept));
    }

    #[test]
    fn a_copy_is_found_once_its_app_is_gone() {
        let root = root("found");
        let kept = draft(mesh(1), "b");
        let mut store = store_in(&root);
        block_on(store.keep(&draft(mesh(2), "a"), SystemTime::now())).unwrap();
        block_on(store.keep(&kept, SystemTime::now())).unwrap();
        assert!(left_in(&root).is_empty(), "it is running");

        // The system also does this when an app ends in any way.
        drop(store);
        let left = left_in(&root);
        assert_eq!(left[0].name.as_deref(), Some("cow.distill"));
        assert!(left_in(&root).is_empty(), "it is held");
        drop(left);
        assert_eq!(parts(&draft_in(&root)), parts(&kept));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The app may start in another folder the next time, where the same path would be a
    /// different file.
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

    /// The user is always told about a copy before it is removed, however old it is.
    #[test]
    fn only_the_newest_copies_are_kept() {
        let root = root("most");
        let count = || std::fs::read_dir(&root).unwrap().count();
        let hours_ago = |hours: u64| SystemTime::now() - Duration::from_hours(hours);
        for i in 0..=MOST_KEPT {
            let draft = draft(mesh(1), &i.to_string());
            let taken = hours_ago(10_000 + i as u64);
            block_on(store_in(&root).keep(&draft, taken)).unwrap();
        }
        let left = left_in(&root);
        assert_eq!((left.len(), count()), (MOST_KEPT + 1, MOST_KEPT + 1));
        for lost in &left {
            block_on(lost.copy.tell()).unwrap();
        }
        drop(left);

        let left = left_in(&root);
        assert_eq!((left.len(), count()), (MOST_KEPT, MOST_KEPT));
        assert!(
            left.iter()
                .all(|lost| lost.taken > hours_ago(10_000 + MOST_KEPT as u64))
        );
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

    /// The copy may contain work, so it is not skipped.
    #[test]
    fn a_copy_whose_file_cannot_be_read_at_all_is_told_of() {
        let root = root("no-read");
        // If a folder has the name of the file, it cannot be read as a file.
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let name = now.as_nanos().to_string();
        std::fs::create_dir_all(root.join(name).join(DRAFT)).unwrap();
        let left = left_in(&root);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, None);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// There is nothing to restore in such a copy, and its mesh may be large.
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

    #[test]
    fn a_copy_says_whether_its_object_was_saved_since() {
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

    /// A copy that cannot be removed still belongs to the app. It is therefore not offered as a
    /// lost one, and is removed as soon as possible.
    #[test]
    fn a_copy_that_cannot_be_removed_is_tried_again() {
        let root = root("stuck");
        let mut store = store_in(&root);
        block_on(store.keep(&draft(mesh(1), "a"), SystemTime::now())).unwrap();
        // If a folder has the name of the file, it cannot be removed as a file.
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

    /// Writing a large mesh takes a while, and the object may be saved in the meantime.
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

    /// Such a copy may be incomplete, and may not be held any more.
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

        // It is removed as soon as possible, and not only when there is nothing more to lose.
        std::fs::remove_dir(half.join(DRAFT)).unwrap();
        block_on(store.keep(&draft(mesh(1), "c"), SystemTime::now())).unwrap();
        assert!(!half.exists());
        block_on(store.forget()).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}
