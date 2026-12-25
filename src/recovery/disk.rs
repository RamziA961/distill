//! Recovery copies on disk: a folder for each running app with changes to lose, in one folder
//! for them all. In it is the object, unpacked, so a change writes its steps and not its mesh;
//! and a file the app holds locked for as long as it runs, however it ends, which tells a copy
//! left behind from one in use.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use distill_core::object::{MESH, ObjectFile, ObjectFileError, SourceFile, TEXT};
use serde::{Deserialize, Serialize};

use crate::{files, object::Draft};

/// The files beside the object's: what a [`Draft`] has besides it, and the one held locked.
const DETAILS: &str = "details.json";
const LOCK: &str = "lock";

/// Where the app keeps its copy.
pub struct Store {
    /// The folder of every app's copies.
    root: PathBuf,
    /// This app's, while it has one.
    copy: Option<CopyFolder>,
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
    pub draft: Draft,
    /// How long ago it was last written.
    pub age: Duration,
    copy: CopyFolder,
}

#[derive(Serialize, Deserialize)]
struct Details {
    name: String,
    path: Option<PathBuf>,
}

/// The user's folder for copies, if the platform has a place for it.
pub fn users_folder() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("distill/recovery"))
}

impl Store {
    /// The store in the folder `root`, made when it is first needed.
    pub fn new(root: PathBuf) -> Self {
        Self { root, copy: None }
    }

    /// Keeps a copy of `draft` in place of the last. Stopped at any moment, it leaves the last,
    /// the new or, if they are of different meshes, neither.
    pub fn keep(&mut self, draft: &Draft) -> io::Result<()> {
        let copy = match &mut self.copy {
            Some(copy) => copy,
            none => none.insert(CopyFolder::create(&self.root)?),
        };
        copy.write(draft)
    }

    /// Removes the copy, as there is nothing to lose.
    pub fn forget(&mut self) -> io::Result<()> {
        self.copy.take().map_or(Ok(()), CopyFolder::remove)
    }

    /// The copies apps left behind, the newest first. Each is held until it is dropped, so no
    /// other app finds it.
    pub fn lost(&self) -> Vec<Lost> {
        let Ok(folders) = std::fs::read_dir(&self.root) else {
            // There is none before the first copy.
            return Vec::new();
        };
        let mut lost: Vec<Lost> = folders
            .filter_map(|folder| {
                let folder = folder.ok()?.path();
                Lost::read(&folder)
                    .inspect_err(|error| {
                        bevy::log::warn!("No copy to recover in {}: {error}", folder.display());
                    })
                    .ok()?
            })
            .collect();
        lost.sort_by_key(|lost| lost.age);
        lost
    }

    /// Takes up `lost` as this app's copy, in place of its own. Give its draft to
    /// [`Self::keep`] and only what has changed since is written.
    pub fn adopt(&mut self, lost: Lost) -> io::Result<()> {
        self.forget()?;
        self.copy = Some(lost.copy);
        Ok(())
    }
}

impl Lost {
    /// The copy in `folder`, or `None` if there is none, or its app is running.
    fn read(folder: &Path) -> Result<Option<Self>, ObjectFileError> {
        let text = folder.join(TEXT);
        if !text.is_file() {
            return Ok(None);
        }
        let Some(lock) = lock(folder)? else {
            return Ok(None);
        };
        let written = std::fs::metadata(&text)?.modified()?;
        let details = std::fs::read(folder.join(DETAILS))?;
        let Details { name, path } = serde_json::from_slice(&details).map_err(io::Error::from)?;
        let file = ObjectFile::from_parts(std::fs::read(&text)?, |_| {
            Ok(std::fs::read(folder.join(MESH))?)
        })?;
        Ok(Some(Self {
            // The clock may have been set back since.
            age: SystemTime::now()
                .duration_since(written)
                .unwrap_or_default(),
            copy: CopyFolder {
                folder: folder.to_path_buf(),
                source: Some(file.source.clone()),
                _lock: lock,
            },
            draft: Draft { name, path, file },
        }))
    }

    /// Removes it, as it is not wanted.
    pub fn discard(self) -> io::Result<()> {
        self.copy.remove()
    }
}

impl CopyFolder {
    fn create(root: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(root)?;
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = since.unwrap_or_default().as_nanos();
        let folder = root.join(format!("{now}-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        let lock = lock(&folder)?.ok_or_else(|| io::Error::other("another app holds it"))?;
        Ok(Self {
            folder,
            source: None,
            _lock: lock,
        })
    }

    fn write(&mut self, draft: &Draft) -> io::Result<()> {
        let source = &draft.file.source;
        if !self.source.as_ref().is_some_and(|last| last.is(source)) {
            // Without its text there is no copy, so the last steps are never found with the
            // new mesh.
            self.source = None;
            remove_file(&self.folder.join(TEXT))?;
            if let SourceFile::Mesh(mesh) = source {
                let mut glb = Vec::new();
                mesh.write_glb(&mut glb)?;
                files::replace(&self.folder.join(MESH), &glb)?;
            }
            self.source = Some(source.clone());
        }
        let details = Details {
            name: draft.name.clone(),
            // In full, as the app may next start in another folder.
            path: (draft.path.as_ref()).map(std::path::absolute).transpose()?,
        };
        let details = serde_json::to_vec(&details)?;
        files::replace(&self.folder.join(DETAILS), &details)?;
        files::replace(&self.folder.join(TEXT), draft.file.text().as_bytes())
    }

    fn remove(self) -> io::Result<()> {
        // First, so that one only half removed is no copy.
        remove_file(&self.folder.join(TEXT))?;
        std::fs::remove_dir_all(&self.folder)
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
        store.keep(&draft(mesh(2), "a")).unwrap();
        store.keep(&kept).unwrap();
        assert!(Store::new(root.clone()).lost().is_empty(), "it is running");

        // As the system does for an app that ends in any way.
        drop(store);
        let lost = Store::new(root.clone()).lost();
        assert_eq!(lost.len(), 1);
        assert_eq!(parts(&lost[0].draft), parts(&kept));
        assert!(Store::new(root.clone()).lost().is_empty(), "it is held");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The app may next start in another folder, where the same path is another file.
    #[test]
    fn where_it_is_saved_is_kept_in_full() {
        let root = root("path");
        let mut draft = draft(mesh(1), "a");
        draft.path = Some("models/cow.distill".into());
        Store::new(root.clone()).keep(&draft).unwrap();
        let lost = Store::new(root.clone()).lost();
        let here = std::env::current_dir().unwrap();
        assert_eq!(lost[0].draft.path, Some(here.join("models/cow.distill")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_change_to_the_steps_does_not_write_the_mesh_again() {
        let root = root("once");
        let source = mesh(1);
        let mut store = Store::new(root.clone());
        store.keep(&draft(source.clone(), "a")).unwrap();
        let file = store.copy.as_ref().unwrap().folder.join(MESH);
        std::fs::write(&file, "as it was").unwrap();
        store.keep(&draft(source, "b")).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"as it was");
        store.keep(&draft(mesh(2), "b")).unwrap();
        assert_ne!(std::fs::read(&file).unwrap(), b"as it was");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nothing_is_left_once_it_is_forgotten() {
        let root = root("forgotten");
        let mut store = Store::new(root.clone());
        store.forget().unwrap();
        let blank = SourceFile::Blank(WorkBox::default());
        store.keep(&draft(blank.clone(), "a")).unwrap();
        store.forget().unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);

        store.keep(&draft(blank, "b")).unwrap();
        drop(store);
        let lost = Store::new(root.clone()).lost().remove(0);
        lost.discard().unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A copy taken up goes on as this app's: it is never without one.
    #[test]
    fn a_copy_taken_up_is_kept_in_its_place() {
        let root = root("adopted");
        let mut store = Store::new(root.clone());
        store.keep(&draft(mesh(1), "a")).unwrap();
        drop(store);

        let mut store = Store::new(root.clone());
        let lost = store.lost().remove(0);
        let mut restored = lost.draft.clone();
        store.adopt(lost).unwrap();
        restored.file.steps.clear();
        store.keep(&restored).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        drop(store);
        let lost = Store::new(root.clone()).lost();
        assert_eq!(parts(&lost[0].draft), parts(&restored));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_broken_copy_does_not_hide_a_whole_one() {
        let root = root("broken");
        for script in ["a", "b"] {
            Store::new(root.clone())
                .keep(&draft(mesh(1), script))
                .unwrap();
        }
        let one = std::fs::read_dir(&root).unwrap().next().unwrap().unwrap();
        std::fs::write(one.path().join(TEXT), "(format: 1").unwrap();
        assert_eq!(Store::new(root.clone()).lost().len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
