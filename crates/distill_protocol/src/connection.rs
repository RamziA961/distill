//! How the app and its clients reach each other on one computer.
//!
//! Every window of the app listens on a local socket of its own, which is a named pipe on
//! Windows. Unlike a network port, web pages and other computers cannot reach it, and only
//! programs of the same user can. All windows note themselves in one folder, where clients find
//! them.
//!
//! A client sends a [`Request`] as one line of JSON, and the app answers with an [`Answer`], also
//! on one line. A connection can carry several requests, one after the other.

use std::{
    ffi::OsString,
    fmt, fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    str::FromStr,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use interprocess::{
    ConnectWaitMode,
    local_socket::{Listener, ListenerOptions, Name, Stream, prelude::*},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A window of the app. It is the id of the window's process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WindowId(u32);

impl WindowId {
    /// The window of this process.
    pub fn own() -> Self {
        Self(std::process::id())
    }
}

impl From<u32> for WindowId {
    fn from(process: u32) -> Self {
        Self(process)
    }
}

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for WindowId {
    type Err = std::num::ParseIntError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self)
    }
}

/// A call to one of the app's methods (see [`crate::method`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
    /// Where relative paths in `params` start, which is the folder that the client runs in.
    /// Without it, the app refuses them (see [`crate::Paths`]).
    #[serde(default)]
    pub folder: Option<PathBuf>,
}

/// What the app answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Result(Value),
    Error(Refusal),
}

/// Why the app did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Refusal {
    /// One of the crate's error codes, such as [`crate::NOT_READY`], or one of JSON-RPC's.
    pub code: i16,
    pub message: String,
}

/// The folder in which all windows note themselves.
#[derive(Clone, Debug)]
pub struct Windows(PathBuf);

impl Windows {
    /// The user's folder for this, if the platform has one.
    pub fn users() -> Option<Self> {
        let folder = runtime_folder().or_else(dirs::data_local_dir)?;
        Some(Self(folder.join("distill/windows")))
    }

    /// Uses `folder`, which is created when a window first listens.
    pub fn in_folder(folder: PathBuf) -> Self {
        Self(folder)
    }

    /// Starts to listen as the window `id`. Clients find the window from then on.
    pub fn listen(&self, id: WindowId) -> io::Result<Listening> {
        create_private_folder(&self.0)?;
        let file = self.file(id);
        // A crashed window whose process had the same id may have left this behind.
        remove(&file)?;
        // Clients remove the files of windows that do not answer. So that they never remove one
        // that is about to, the file only gets its name once the window listens.
        let unready = self.0.join(format!("{id}.new"));
        remove(&unready)?;
        if cfg!(windows) {
            // A named pipe is not a file, so make one for clients to find, which says its name.
            fs::write(&unready, new_pipe())?;
        }
        let listener = ListenerOptions::new()
            .name(name(&unready)?)
            .reclaim_name(false)
            .create_sync()?;
        fs::rename(&unready, &file)?;
        Ok(Listening { listener, file })
    }

    /// The windows that are open, oldest process id first. What crashed windows have left behind
    /// is removed.
    pub fn open(&self) -> io::Result<Vec<WindowId>> {
        let files = match fs::read_dir(&self.0) {
            // The folder does not exist before the first window.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            files => files?,
        };
        let mut open = Vec::new();
        for file in files.flatten() {
            let Some(id) = (file.file_name().to_str()).and_then(|name| name.parse().ok()) else {
                continue;
            };
            match self.connect(id) {
                Ok(_) => open.push(id),
                // It is not a window, whether or not the file can be removed.
                Err(error) if is_gone(&error) => _ = remove(&file.path()),
                // It is there, but cannot answer now.
                Err(_) => open.push(id),
            }
        }
        open.sort();
        Ok(open)
    }

    /// Waits until no other agent is opening a window, and keeps others from doing so until the
    /// result is dropped. Without this, two agents could both count the windows before either has
    /// opened one, and go over the user's limit. Fails if it is not its turn by `deadline`.
    ///
    /// The system releases the lock if the process that holds it ends in any way.
    pub fn lock_opening(&self, deadline: Instant) -> io::Result<fs::File> {
        create_private_folder(&self.0)?;
        // It stays there, because removing it could let two processes lock different files.
        let file = fs::File::create(self.0.join("opening.lock"))?;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(fs::TryLockError::Error(error)) => return Err(error),
                Err(fs::TryLockError::WouldBlock) if Instant::now() >= deadline => {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                Err(fs::TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    /// Connects to the window `id`. Fails if the window does not accept this within
    /// [`CONNECT_PATIENCE`], such as when its process is frozen.
    pub fn connect(&self, id: WindowId) -> io::Result<Connection> {
        let stream = connect(&self.file(id))?;
        Ok(Connection(BufReader::new(stream)))
    }

    fn file(&self, id: WindowId) -> PathBuf {
        self.0.join(id.to_string())
    }
}

/// How long a window may take to accept a client. It has a thread that does nothing else.
const CONNECT_PATIENCE: Duration = Duration::from_secs(1);

#[cfg(not(windows))]
fn connect(file: &Path) -> io::Result<Stream> {
    interprocess::local_socket::ConnectOptions::new()
        .name(name(file)?)
        .wait_mode(ConnectWaitMode::Timeout(CONNECT_PATIENCE))
        .connect_sync()
}

/// Does the same with a named pipe, for which `ConnectOptions` ignores the time limit.
#[cfg(windows)]
fn connect(file: &Path) -> io::Result<Stream> {
    use std::os::windows::io::OwnedHandle;

    use interprocess::os::windows::named_pipe::{DuplexPipeStream, local_socket, pipe_mode::Bytes};

    let pipe = DuplexPipeStream::<Bytes>::connect_by_path_with_wait_mode(
        fs::read_to_string(file)?.as_str(),
        ConnectWaitMode::Timeout(CONNECT_PATIENCE),
    )?;
    let handle = OwnedHandle::try_from(pipe).map_err(|_| io::ErrorKind::Other)?;
    let stream = local_socket::Stream::try_from(handle).map_err(|_| io::ErrorKind::Other)?;
    Ok(stream.into())
}

/// The folder that Linux keeps for what the user's programs need while they run. `XDG_RUNTIME_DIR`
/// names it, but is not used. MCP clients often start servers without it, and those have to look
/// in the same folder as the app.
#[cfg(target_os = "linux")]
pub fn runtime_folder() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let user = fs::metadata("/proc/self").ok()?.uid();
    let folder = PathBuf::from(format!("/run/user/{user}"));
    folder.is_dir().then_some(folder)
}

/// Other systems have no such folder.
#[cfg(not(target_os = "linux"))]
pub fn runtime_folder() -> Option<PathBuf> {
    None
}

/// Whether `error` says that no window listens any more.
fn is_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
    )
}

/// A name for a pipe that no other has. All pipes on the computer share one list of names.
fn new_pipe() -> String {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let number = MADE.fetch_add(1, Ordering::Relaxed);
    format!(r"\\.\pipe\distill-{}-{number}", std::process::id())
}

/// The name of the socket that `file` stands for. On Windows, the file contains it. On other
/// systems, the file is the socket.
fn name(file: &Path) -> io::Result<Name<'static>> {
    use interprocess::local_socket::{GenericFilePath, ToFsName};
    let name = match cfg!(windows) {
        true => OsString::from(fs::read_to_string(file)?),
        false => file.as_os_str().to_owned(),
    };
    name.to_fs_name::<GenericFilePath>()
}

/// Creates `folder` so that only the user can open it, and so can connect to what is in it.
fn create_private_folder(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)?;
    // It may have been there already.
    #[cfg(unix)]
    fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Removes `file`, if it is there.
fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A window that listens. Clients no longer find it once this is dropped.
pub struct Listening {
    listener: Listener,
    file: PathBuf,
}

impl Listening {
    /// Waits for the next client.
    pub fn accept(&self) -> io::Result<Connection> {
        Ok(Connection(BufReader::new(self.listener.accept()?)))
    }

    /// Something that takes the window out of the clients' sight when it is dropped, for a
    /// thread other than the one that listens.
    pub fn listed(&self) -> Listed {
        Listed(self.file.clone())
    }
}

/// See [`Listening::listed`].
pub struct Listed(PathBuf);

impl Drop for Listed {
    fn drop(&mut self) {
        _ = remove(&self.0);
    }
}

/// A connection between a client and a window.
pub struct Connection(BufReader<Stream>);

impl Connection {
    /// Sends `request` and waits for the answer, for at most `patience`. The waiting is done on
    /// another thread, because named pipes have no time limit of their own.
    pub fn call(mut self, request: Request, patience: Duration) -> io::Result<Answer> {
        let (answered, answer) = mpsc::channel();
        thread::spawn(move || {
            let answer = self.send(&request).and_then(|()| self.receive());
            // Nobody is there to hear it if it took too long.
            _ = answered.send(answer);
        });
        match answer.recv_timeout(patience) {
            Ok(answer) => answer?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into()),
            Err(_) => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    /// Sends a [`Request`] or an [`Answer`].
    pub fn send(&mut self, message: &impl Serialize) -> io::Result<()> {
        // JSON has no line breaks of its own, as those in strings are escaped.
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        self.0.get_mut().write_all(&line)
    }

    /// Waits for a [`Request`] or an [`Answer`]. Gives `None` once the other side has closed the
    /// connection.
    pub fn receive<T: for<'de> Deserialize<'de>>(&mut self) -> io::Result<Option<T>> {
        let mut line = Vec::new();
        match self.0.read_until(b'\n', &mut line)? {
            0 => Ok(None),
            _ => Ok(Some(serde_json::from_slice(&line)?)),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// An empty folder for one test. Its path is short, as a socket's may not be long.
    fn windows(test: &str) -> Windows {
        let folder = std::env::temp_dir().join(format!("distill-{test}-{}", std::process::id()));
        _ = fs::remove_dir_all(&folder);
        Windows::in_folder(folder)
    }

    /// Opens a window that answers every request with its own id and the request's parameters.
    fn open(windows: &Windows, id: u32) -> Listed {
        let window = windows.listen(WindowId(id)).unwrap();
        let listed = window.listed();
        std::thread::spawn(move || {
            while let Ok(mut client) = window.accept() {
                while let Ok(Some(request)) = client.receive::<Request>() {
                    let answer = Answer::Result(json!([id, request.params]));
                    client.send(&answer).unwrap();
                }
            }
        });
        listed
    }

    fn ask(windows: &Windows, id: u32, params: Value) -> Answer {
        let request = Request {
            method: "test".into(),
            params: Some(params),
            folder: None,
        };
        let window = windows.connect(WindowId(id)).unwrap();
        window.call(request, Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn a_window_that_does_not_answer_is_not_waited_for_forever() {
        let windows = windows("silent");
        let _silent = windows.listen(WindowId(5)).unwrap();
        let request = Request {
            method: "test".into(),
            params: None,
            folder: None,
        };
        let window = windows.connect(WindowId(5)).unwrap();
        let error = window.call(request, Duration::from_millis(50)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    /// The clean-up may fail, such as in a sandbox that can only read the folder.
    #[cfg(unix)]
    #[test]
    fn a_window_is_found_beside_a_crashed_one_that_cannot_be_removed() {
        use std::os::unix::fs::PermissionsExt;
        let windows = windows("read-only");
        drop(windows.listen(WindowId(6)).unwrap());
        let _open = open(&windows, 7);
        let allow = |mode| {
            fs::set_permissions(&windows.0, fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(0o500);
        let found = windows.open();
        allow(0o700);
        assert_eq!(found.unwrap(), [WindowId(7)]);
    }

    #[test]
    fn each_open_window_is_found_and_answers_for_itself() {
        let windows = windows("each");
        assert_eq!(windows.open().unwrap(), []);
        let first = open(&windows, 1);
        let _second = open(&windows, 2);
        assert_eq!(windows.open().unwrap(), [WindowId(1), WindowId(2)]);
        for id in [1, 2] {
            // Longer than what is read at once, and with a line break.
            let script = "a\n".repeat(100_000);
            let answer = ask(&windows, id, json!(script));
            assert_eq!(answer, Answer::Result(json!([id, script])));
        }
        drop(first);
        assert_eq!(windows.open().unwrap(), [WindowId(2)]);
    }

    #[test]
    fn a_window_that_crashed_is_not_found() {
        let windows = windows("crashed");
        // This closes the socket and leaves its file, as a crash does.
        drop(windows.listen(WindowId(3)).unwrap());
        assert!(windows.file(WindowId(3)).exists());
        assert_eq!(windows.open().unwrap(), []);
        assert!(!windows.file(WindowId(3)).exists());
        // A new process may get the same id.
        drop(windows.listen(WindowId(3)).unwrap());
        let _again = open(&windows, 3);
        assert_eq!(windows.open().unwrap(), [WindowId(3)]);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_open_the_folder() {
        use std::os::unix::fs::PermissionsExt;
        let windows = windows("private");
        fs::create_dir_all(&windows.0).unwrap();
        fs::set_permissions(&windows.0, fs::Permissions::from_mode(0o755)).unwrap();
        let _window = open(&windows, 4);
        let mode = fs::metadata(&windows.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_window_is_only_found_in_its_own_folder() {
        let [one, two] = ["folder-one", "folder-two"].map(windows);
        let _first = open(&one, 8);
        assert_eq!(two.open().unwrap(), []);
        let second = open(&two, 8);
        assert_eq!(ask(&two, 8, json!(1)), Answer::Result(json!([8, 1])));
        drop(second);
        assert_eq!(one.open().unwrap(), [WindowId(8)]);
    }

    /// Such as one whose process is frozen. It is still open, and must not hold up a client that
    /// looks for windows.
    #[test]
    fn a_window_that_accepts_nobody_does_not_hold_up_clients() {
        let windows = windows("frozen");
        let _frozen = windows.listen(WindowId(9)).unwrap();
        let _open = open(&windows, 10);
        let start = std::time::Instant::now();
        for _ in 0..3 {
            assert_eq!(windows.open().unwrap(), [WindowId(9), WindowId(10)]);
        }
        assert!(start.elapsed() < 6 * CONNECT_PATIENCE);
    }
}
