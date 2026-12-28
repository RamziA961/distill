//! Writes the user's files. This is the only place that decides whether a file may be replaced:
//! the user can replace any, and an agent only the file of the open object and those that agents
//! exported. What a file contained is remembered in a [`Mark`], so that changes by others are
//! noticed.

use std::{
    collections::HashMap,
    fs::{self, File},
    hash::{DefaultHasher, Hasher},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use super::write_whole;
use crate::{error::UserError, object::Actor};

/// What a file contained when the app last read or wrote it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// When the file was written and its size, if this is known. While they are the same, the
    /// contents do not have to be read again.
    stamp: Option<Stamp>,
    /// A hash of the contents.
    contents: u64,
}

type Stamp = (SystemTime, u64);

impl Mark {
    /// The mark of a file with these `contents`.
    pub fn of(contents: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        hasher.write(contents);
        Self {
            stamp: None,
            contents: hasher.finish(),
        }
    }

    /// The mark of the file at `path` as it is now, if it can be read.
    pub fn of_file(path: &Path) -> Option<Self> {
        let mut marking = Marking::new(io::sink());
        io::copy(&mut File::open(path).ok()?, &mut marking).ok()?;
        Some(marking.finish().1)
    }

    /// The same mark for a file that has just been written to `path`.
    fn written_to(self, path: &Path) -> Self {
        Self {
            stamp: stamp(path),
            ..self
        }
    }

    /// Whether the file at `path` still has the same contents. Programs such as Git can write a
    /// file again without changing it, so the time alone does not decide this.
    fn is_on(&self, path: &Path) -> bool {
        (self.stamp.is_some() && self.stamp == stamp(path))
            || Self::of_file(path).is_some_and(|now| now.contents == self.contents)
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    let file = fs::metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

/// Passes on what is written, and makes the [`Mark`] of it.
pub(super) struct Marking<W> {
    out: W,
    hasher: DefaultHasher,
}

impl<W: Write> Marking<W> {
    pub fn new(out: W) -> Self {
        Self {
            out,
            hasher: DefaultHasher::new(),
        }
    }

    /// What was written to, and the mark of everything that was written.
    pub fn finish(self) -> (W, Mark) {
        let mark = Mark {
            stamp: None,
            contents: self.hasher.finish(),
        };
        (self.out, mark)
    }
}

impl<W: Write> Write for Marking<W> {
    fn write(&mut self, contents: &[u8]) -> io::Result<usize> {
        let written = self.out.write(contents)?;
        self.hasher.write(&contents[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Files, by path, with their marks.
pub type Marks = HashMap<PathBuf, Mark>;

/// Writes files for the user or for an agent.
pub struct Writer {
    /// The existing files that may be replaced, as long as they are as they were. If this is
    /// `None`, any may be. The paths are as [`same_for_all`] gives them.
    known: Option<Marks>,
    /// Files that did not exist. They are empty until they are written, and those that still are
    /// at the end are removed again.
    claimed: Vec<PathBuf>,
    written: Mutex<Marks>,
}

/// Why an agent cannot write a file, and what it can do instead.
#[derive(Debug, thiserror::Error)]
pub enum ClaimError {
    #[error(
        "{} exists already, and was not replaced. Use another name. Only set `overwrite` if the \
         user wants it replaced.", .0.display()
    )]
    Taken(PathBuf),
    #[error(
        "{} was not replaced, because it has changed since it was last opened or written in this \
         window. Another window may have saved it. Use another name, or open it again to get the \
         changes. Only set `overwrite` if the user wants to lose them.", .0.display()
    )]
    Changed(PathBuf),
    #[error("Cannot write {}: {error}", .path.display())]
    Io { path: PathBuf, error: io::Error },
}

impl From<ClaimError> for UserError {
    fn from(error: ClaimError) -> Self {
        Self::new(error.to_string())
    }
}

impl Writer {
    /// Writes for the user, who has picked the files and can replace any.
    pub fn of_user() -> Self {
        Self::new(None)
    }

    /// Writes for `by`. An agent can replace the files in `known`, or any if it is to
    /// `overwrite` them.
    pub fn of(by: Actor, overwrite: bool, known: Marks) -> Self {
        let known = || {
            let marks = known.into_iter();
            marks
                .map(|(path, mark)| (same_for_all(&path), mark))
                .collect()
        };
        Self::new((by == Actor::Agent && !overwrite).then(known))
    }

    fn new(known: Option<Marks>) -> Self {
        Self {
            known,
            claimed: Vec::new(),
            written: Mutex::default(),
        }
    }

    /// Checks that all of `paths` can be written, and keeps their names free. This has to be
    /// done before any of them is written, so that nothing is left half done.
    pub fn claim(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> Result<(), ClaimError> {
        let Some(known) = &self.known else {
            return Ok(());
        };
        for path in paths {
            // This fails if the file exists, even if it has only just appeared.
            match File::create_new(&path) {
                Ok(_) => self.claimed.push(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    match known.get(&same_for_all(&path)) {
                        Some(mark) if mark.is_on(&path) => {}
                        Some(_) => return Err(ClaimError::Changed(path)),
                        None => return Err(ClaimError::Taken(path)),
                    }
                }
                Err(error) => return Err(ClaimError::Io { path, error }),
            }
        }
        Ok(())
    }

    /// Writes the output of `write` to `path`, which must have been claimed. Several files can
    /// be written at the same time. Fails if someone else has written the file since then.
    pub fn write(
        &self,
        path: &Path,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<Mark> {
        let mark = write_whole(path, write, || self.check(path))?.written_to(path);
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        written.insert(path.to_path_buf(), mark);
        Ok(mark)
    }

    /// Checks that `path` is still as it was when it was claimed. Making the contents can take
    /// long enough for someone else to write there.
    fn check(&self, path: &Path) -> io::Result<()> {
        let Some(known) = &self.known else {
            return Ok(());
        };
        let unchanged = match fs::metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            Err(error) => return Err(error),
            Ok(file) if self.claimed.iter().any(|claimed| claimed == path) => file.len() == 0,
            Ok(_) => (known.get(&same_for_all(path))).is_some_and(|mark| mark.is_on(path)),
        };
        match unchanged {
            true => Ok(()),
            false => Err(io::Error::other(
                "something else has just written this file, which was not replaced",
            )),
        }
    }

    /// The files that were written.
    pub fn written(&self) -> Marks {
        let written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        written.clone()
    }
}

/// `path` in the form that is the same however it was written, such as with `..`, through a link
/// or, on some systems, in other letters. A file that does not exist keeps its path.
fn same_for_all(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Drop for Writer {
    fn drop(&mut self) {
        for path in &self.claimed {
            if fs::metadata(path).is_ok_and(|file| file.len() == 0) {
                _ = fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = format!("distill-guard-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_mark_tells_new_contents_from_the_same_written_again() {
        let path = folder("mark").join("a");
        fs::write(&path, "before").unwrap();
        let mark = Mark::of(b"before").written_to(&path);
        assert!(mark.is_on(&path));
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        let touch = |contents: &str| {
            fs::write(&path, contents).unwrap();
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(later).unwrap();
        };
        touch("before");
        assert!(mark.is_on(&path));
        // It has the same size.
        touch("behind");
        assert!(!mark.is_on(&path));
        fs::remove_file(&path).unwrap();
        assert!(!mark.is_on(&path));
    }

    #[test]
    fn a_mark_does_not_depend_on_how_the_contents_are_split() {
        let mut marking = Marking::new(Vec::new());
        for part in ["a", "bcdefghij", "", "klm"] {
            marking.write_all(part.as_bytes()).unwrap();
        }
        let (written, mark) = marking.finish();
        assert_eq!(mark, Mark::of(&written));
    }

    #[test]
    fn an_agent_gets_all_names_or_none() {
        let folder = folder("claims");
        let [new, taken, own] = ["new", "taken", "own"].map(|name| folder.join(name));
        fs::write(&taken, "theirs").unwrap();
        fs::write(&own, "mine").unwrap();
        let known = Marks::from([(own.clone(), Mark::of(b"mine"))]);
        let agent = || Writer::of(Actor::Agent, false, known.clone());

        let mut writer = agent();
        writer.claim([new.clone(), own.clone()]).unwrap();
        assert!(new.exists());
        writer
            .write(&own, |out| out.write_all(b"mine again"))
            .unwrap();
        let written = writer.written();
        assert!(written[&own].is_on(&own));
        drop(writer);
        assert!(!new.exists(), "it was claimed, but not written");

        let refused = agent().claim([new.clone(), taken.clone()]);
        assert!(matches!(refused, Err(ClaimError::Taken(path)) if path == taken));
        assert!(!new.exists());
        // It is not as it was in `known`.
        let refused = agent().claim([own.clone()]);
        assert!(matches!(refused, Err(ClaimError::Changed(path)) if path == own));

        // The same file by another path.
        let known = Marks::from([(own.clone(), Mark::of_file(&own).unwrap())]);
        let name = folder.file_name().unwrap();
        let roundabout = folder.join("..").join(name).join("own");
        let mut writer = Writer::of(Actor::Agent, false, known);
        writer.claim([roundabout.clone(), new.clone()]).unwrap();
        // Others write to both files after they were claimed.
        for path in [&roundabout, &new] {
            fs::write(path, "in the meantime").unwrap();
            assert!(writer.write(path, |out| out.write_all(b"mine")).is_err());
            assert_eq!(fs::read(path).unwrap(), b"in the meantime");
        }
        drop(writer);
        assert!(new.exists(), "it is not ours to remove");

        for mut writer in [
            Writer::of_user(),
            Writer::of(Actor::You, false, Marks::new()),
            Writer::of(Actor::Agent, true, Marks::new()),
        ] {
            writer.claim([taken.clone(), own.clone()]).unwrap();
        }
        assert_eq!(fs::read(&taken).unwrap(), b"theirs");
    }
}
