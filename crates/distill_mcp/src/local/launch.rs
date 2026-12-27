//! Opens a new window of the app, which stays open when the agent's session ends.

use std::{
    env, fs, io,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use distill_protocol::{
    connection::{Request, WindowId, Windows, runtime_folder},
    method,
};

use super::client::CallError;

/// How long a window may take to open. Many clients give up on a tool after a minute, and it is
/// better if they hear why.
const PATIENCE: Duration = Duration::from_secs(45);

/// The variables that a program needs to open a window on Linux and to show file dialogs there.
const DESKTOP: [&str; 7] = [
    "DBUS_SESSION_BUS_ADDRESS",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_TYPE",
];

/// Runs the command that `app` makes, which opens a window, and waits until the window answers.
pub fn window(app: impl Fn() -> Command, windows: &Windows) -> Result<WindowId, CallError> {
    if env::var_os("DISTILL_NO_AGENTS").is_some() {
        return Err(CallError::Launch(
            "DISTILL_NO_AGENTS is set, so agents could not connect to it.".into(),
        ));
    }
    let log = Log::new()?;
    let desktop = missing_desktop();
    let command = || -> io::Result<Command> {
        let mut app = app();
        // The server's own output goes to the client, so the app must not write to it.
        app.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log.file()?)
            // The agent may be told what is in the log, where colours would be codes.
            .env("NO_COLOR", "1")
            .envs(desktop.iter().cloned());
        Ok(app)
    };
    let mut child =
        spawn_detached(command).map_err(|error| CallError::Launch(error.to_string()))?;
    let window = WindowId::from(child.id());
    if let Err(why) = wait_for_answer(&mut child, windows, window) {
        // It has nothing in it yet. If it has already closed, there is nothing to stop.
        _ = child.kill();
        _ = child.wait();
        return Err(CallError::Launch(format!("{why} {}", log.end())));
    }
    // On Unix, a process that has ended stays in the system's list until it is waited for.
    thread::spawn(move || child.wait());
    Ok(window)
}

/// Waits until `window`, which `child` opens, answers, which it does once it draws. If it does
/// not, says why.
fn wait_for_answer(child: &mut Child, windows: &Windows, window: WindowId) -> Result<(), String> {
    let start = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("It closed again ({status})."));
        }
        let left = PATIENCE.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err(format!("It took more than {} seconds.", PATIENCE.as_secs()));
        }
        let status = Request {
            method: method::STATUS.into(),
            params: None,
        };
        let answer = windows
            .connect(window)
            .and_then(|connection| connection.call(status, left));
        if answer.is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Runs `command` so that it goes on when the client stops this server, or when its terminal
/// closes.
#[cfg(not(windows))]
fn spawn_detached(command: impl Fn() -> io::Result<Command>) -> io::Result<Child> {
    let mut command = command()?;
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn()
}

/// Runs `command` so that it goes on when the client stops this server.
#[cfg(windows)]
fn spawn_detached(command: impl Fn() -> io::Result<Command>) -> io::Result<Child> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x8;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let detached = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    // Some clients put their servers in a job, which takes everything in it along when it ends.
    // Not every job lets a program leave it.
    command()?
        .creation_flags(detached | CREATE_BREAKAWAY_FROM_JOB)
        .spawn()
        .or_else(|_| command()?.creation_flags(detached).spawn())
}

/// The variables of the user's desktop on Linux, if this server was started without them. Many
/// MCP clients only pass on a few variables, such as `PATH`, and without a display no window can
/// open. systemd knows them too.
fn missing_desktop() -> Vec<(String, String)> {
    let is_set = |name: &str| env::var_os(name).is_some_and(|value| !value.is_empty());
    let Some(folder) = runtime_folder() else {
        return Vec::new();
    };
    if is_set("DISPLAY") || is_set("WAYLAND_DISPLAY") {
        return Vec::new();
    }
    let known = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .env("XDG_RUNTIME_DIR", folder)
        .stdin(Stdio::null())
        .output();
    match known {
        Ok(known) => desktop_in(&String::from_utf8_lossy(&known.stdout))
            .filter(|(name, _)| !is_set(name))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// The variables of [`DESKTOP`] in `list`, which has one `NAME=value` on each line.
fn desktop_in(list: &str) -> impl Iterator<Item = (String, String)> {
    list.lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| DESKTOP.contains(name))
        .filter_map(|(name, value)| Some((name.to_string(), unquoted(value)?)))
}

/// `value` as it was before systemd quoted it for a shell. It writes values with spaces or special
/// characters as `$'...'`. One with a character that is written as a code is left out.
fn unquoted(value: &str) -> Option<String> {
    let Some(quoted) = value.strip_prefix("$'") else {
        return Some(value.to_string());
    };
    let mut characters = quoted.strip_suffix('\'')?.chars();
    let mut plain = String::new();
    while let Some(character) = characters.next() {
        plain.push(match character {
            '\\' => characters
                .next()
                .filter(|escaped| !escaped.is_alphanumeric())?,
            other => other,
        });
    }
    Some(plain)
}

/// The file that a new window writes its messages to, so that the agent can be told why it did
/// not open. It is removed when this is dropped.
struct Log(PathBuf);

impl Log {
    fn new() -> io::Result<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let name = format!(
            "distill-launch-{}-{}.log",
            std::process::id(),
            now.map_or(0, |now| now.as_nanos())
        );
        let path = env::temp_dir().join(name);
        fs::File::create_new(&path)?;
        Ok(Self(path))
    }

    fn file(&self) -> io::Result<fs::File> {
        fs::OpenOptions::new().append(true).open(&self.0)
    }

    /// The last lines, which say what went wrong.
    fn end(&self) -> String {
        const LINES: usize = 5;
        let log = fs::read(&self.0).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let lines: Vec<&str> = log.lines().filter(|line| !line.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(LINES)..].join("\n")
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_window_that_does_not_open_says_why() {
        let nowhere = Windows::in_folder(env::temp_dir().join("distill-no-windows"));
        let app = || {
            let mut app = Command::new("sh");
            app.args(["-c", "echo There is no display. >&2; exit 1"]);
            app
        };
        let error = window(app, &nowhere).unwrap_err().to_string();
        assert!(error.contains("There is no display."), "{error}");

        let missing = || Command::new("/nowhere/distill");
        assert!(matches!(
            window(missing, &nowhere),
            Err(CallError::Launch(_))
        ));
    }

    #[test]
    fn only_the_desktops_variables_are_taken() {
        let list = "HOME=/home/me\nDISPLAY=:0\nWAYLAND_DISPLAY=wayland-1\nEDITOR=vi\nnonsense";
        let taken: Vec<_> = desktop_in(list).collect();
        let expected = [("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-1")];
        assert_eq!(taken, expected.map(|(n, v)| (n.into(), v.into())));
    }

    #[test]
    fn a_quoted_variable_is_read_as_it_was() {
        assert_eq!(unquoted(":0").unwrap(), ":0");
        assert_eq!(
            unquoted(r"$'/home/me/X files/it\'s'").unwrap(),
            "/home/me/X files/it's"
        );
        assert_eq!(unquoted(r"$'\x01'"), None);
        assert_eq!(unquoted("$'cut off"), None);
    }
}
