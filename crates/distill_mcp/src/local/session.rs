//! Which window an agent uses. It can choose one or open another, and otherwise keeps the one it
//! has.

use std::{
    path::PathBuf,
    process::Command,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use distill_local::{
    connection::{WindowId, Windows},
    settings::SettingsFile,
};
use distill_protocol::method;
use distill_settings::{Agents, SettingsPlace};
use rmcp::model::Tool;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    client::{App, CallError, choose},
    launch,
    unfinished::Unfinished,
};
use crate::tools::object;

/// How long to wait for each window when listing them. A busy one is listed without its object.
const LIST_PATIENCE: Duration = Duration::from_secs(2);

/// How long to wait while another agent opens a window. This is separate from the time that the
/// agent's own window then has to open, so that a slow one before it does not use that up.
const TURN_PATIENCE: Duration = Duration::from_secs(20);

/// The name of the tool that lists, chooses and opens windows.
pub const TOOL: &str = "windows";

/// The tool, which calls [`Session::windows`].
pub fn tool() -> Tool {
    Tool::new(
        TOOL,
        "Lists the open distill windows: each one's id, the object open in it, whether it has \
            unsaved changes, and which one your tools use. `use` changes to another, and `new` \
            opens an empty one. The user limits how many can be open, and you cannot close one, \
            so only open another if you need two objects at once. You only need this when \
            several are open, or to leave alone what is open: `new`, `open` and `import` open a \
            window by themselves if there is none.",
        object(schema()),
    )
    .with_title("Windows")
}

/// The parameters of [`Session::windows`].
fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "use": {
                "type": "integer",
                "description": "The id of the window to use from now on.",
            },
            "new": {
                "type": "boolean",
                "description": "Opens a new window, with nothing in it, and uses it from now on.",
            },
        },
        "additionalProperties": false,
    })
}

/// What the server remembers about its agent: which window it uses, and which of its work is not
/// finished yet.
pub struct Session {
    windows: Windows,
    settings: SettingsFile,
    /// The app's program, which opens new windows.
    program: PathBuf,
    /// The window that the agent uses, once it has used one. Holding the lock while a window
    /// opens keeps two calls at once from opening two.
    used: Mutex<Option<WindowId>>,
    /// The work that its tools have started and that has not ended yet, in any window.
    unfinished: Unfinished,
}

/// What to do about the windows.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowsParams {
    /// The window to use from now on.
    #[serde(default, rename = "use")]
    pub choose: Option<WindowId>,
    /// Opens a new window and uses it.
    #[serde(default)]
    pub new: bool,
}

impl Session {
    pub fn new(windows: Windows, settings: SettingsFile, program: PathBuf) -> Self {
        Self {
            windows,
            settings,
            program,
            used: Mutex::default(),
            unfinished: Unfinished::default(),
        }
    }

    /// The window to use: the same one as before, or else the only one that is open. If none is
    /// open, `opens` says whether to open one.
    pub fn app(&self, opens: bool) -> Result<App, CallError> {
        self.allowed()?;
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let window = match choose(*used, &self.windows.open()?) {
            Err(CallError::NotRunning) if opens => self.launch()?,
            Err(CallError::Several(_)) => {
                return Err(CallError::Several(self.described()?));
            }
            window => window?,
        };
        *used = Some(window);
        Ok(self.window(window))
    }

    /// Chooses or opens a window if `params` ask for it, and lists all that are open.
    pub fn windows(&self, params: WindowsParams) -> Result<Value, CallError> {
        self.allowed()?;
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        match params {
            WindowsParams {
                choose: Some(_),
                new: true,
            } => {
                return Err(CallError::App(
                    "Either use a window that is open or open a new one, not both.".into(),
                ));
            }
            WindowsParams { new: true, .. } => *used = Some(self.launch()?),
            WindowsParams {
                choose: Some(window),
                ..
            } => *used = Some(choose(Some(window), &self.windows.open()?)?),
            _ => {}
        }
        let windows: Vec<Value> = self
            .listed()?
            .into_iter()
            .map(|(window, status)| {
                let object = status.as_ref().map(|status| &status["object"]);
                let field = |name: &str| object.map_or(&Value::Null, |object| &object[name]);
                json!({
                    "id": window,
                    "used": *used == Some(window),
                    "answers": status.is_some(),
                    "object": field("name"),
                    "path": field("path"),
                    "unsaved": field("unsaved"),
                })
            })
            .collect();
        Ok(json!({ "windows": windows }))
    }

    /// A certain window, whichever one the agent uses now.
    pub fn window(&self, window: WindowId) -> App {
        App {
            windows: self.windows.clone(),
            window,
            unfinished: self.unfinished.clone(),
        }
    }

    /// Cancels all unfinished work, and returns how much there was. Call this when the agent has
    /// left. Otherwise, a long export would go on with nobody to stop it.
    pub fn cancel_all(&self) -> usize {
        let unfinished = self.unfinished.take();
        let count = unfinished.len();
        for (window, work) in unfinished {
            // A window that cannot be reached has probably closed, and its work ended with it.
            _ = self.window(window).cancel(work);
        }
        count
    }

    /// What the settings let agents do, unless the user has turned them off.
    fn allowed(&self) -> Result<Agents, CallError> {
        let agents = self.settings.read().map_err(CallError::Settings)?.agents;
        match agents.enabled {
            true => Ok(agents),
            false => Err(CallError::TurnedOff),
        }
    }

    /// Opens a window, if the user's limit allows another.
    fn launch(&self) -> Result<WindowId, CallError> {
        // Held until the new window answers, so that the next agent counts it.
        let _opening = self
            .windows
            .lock_opening(Instant::now() + TURN_PATIENCE)
            .map_err(|error| {
                CallError::Launch(format!("Another agent is still opening one: {error}."))
            })?;
        let most = self.allowed()?.max_windows;
        let open = self.windows.open()?.len();
        if open >= most {
            return Err(CallError::TooMany(open, most));
        }
        launch::window(|| Command::new(&self.program), &self.windows)
    }

    /// Every open window with its status, or none if it is too busy to answer.
    fn listed(&self) -> Result<Vec<(WindowId, Option<Value>)>, CallError> {
        let status = |window| {
            let app = self.window(window);
            let status = app.call_within(LIST_PATIENCE, method::STATUS, json!({}));
            (window, status.ok())
        };
        Ok(self.windows.open()?.into_iter().map(status).collect())
    }

    /// The open windows in words, such as `12 (cow.distill), 34 (nothing)`.
    fn described(&self) -> Result<String, CallError> {
        let windows = self.listed()?.into_iter().map(|(window, status)| {
            let object = match &status {
                Some(status) => status["object"]["name"].as_str().unwrap_or("nothing"),
                None => "busy, so it is not known what is open",
            };
            format!("{window} ({object})")
        });
        Ok(windows.collect::<Vec<_>>().join(", "))
    }
}

#[cfg(test)]
mod tests {
    use std::env;

    use distill_protocol::{Answer, Request};
    use distill_settings::Settings;

    use super::*;

    /// Opens a window that answers everything with a status in which `object` is open.
    fn open(windows: &Windows, id: u32, object: &'static str) {
        let window = windows.listen(id.into()).unwrap();
        std::thread::spawn(move || {
            while let Ok(mut client) = window.accept() {
                while let Ok(Some(_)) = client.receive::<Request>() {
                    let status = json!({ "object": { "name": object, "unsaved": true } });
                    _ = client.send(&Answer::Result(status));
                }
            }
        });
    }

    /// The session of an agent, with a folder of its own for the windows.
    fn session(name: &str) -> Session {
        let folder = format!("distill-mcp-{name}-{}", std::process::id());
        let windows = Windows::in_folder(env::temp_dir().join(&folder));
        let settings = env::temp_dir().join(format!("{folder}.json"));
        _ = std::fs::remove_file(&settings);
        let settings = SettingsFile::at(settings);
        Session::new(windows, settings, "/nowhere/distill".into())
    }

    #[test]
    fn an_agent_keeps_its_window_when_others_open() {
        let session = session("keeps");
        assert!(matches!(session.app(false), Err(CallError::NotRunning)));
        open(&session.windows, 1, "cow");
        assert_eq!(session.app(false).unwrap().window, 1.into());
        open(&session.windows, 2, "bunny");
        assert_eq!(session.app(false).unwrap().window, 1.into());
        session
            .windows(WindowsParams {
                choose: Some(2.into()),
                new: false,
            })
            .unwrap();
        assert_eq!(session.app(false).unwrap().window, 2.into());
        // Not even a command that may open a window replaces one that has closed.
        *session.used.lock().unwrap() = Some(3.into());
        assert!(matches!(session.app(true), Err(CallError::Closed(_))));
    }

    #[test]
    fn an_agent_chooses_between_windows_by_what_is_open_in_them() {
        let session = session("chooses");
        open(&session.windows, 1, "cow");
        open(&session.windows, 2, "bunny");
        // This one listens but never answers.
        let _busy = session.windows.listen(3.into()).unwrap();
        let error = session.app(true).unwrap_err().to_string();
        assert!(error.contains("1 (cow), 2 (bunny), 3 (busy"), "{error}");
        let listed = session.windows(WindowsParams::default()).unwrap();
        assert_eq!(listed["windows"][1]["object"], "bunny");
        assert_eq!(listed["windows"][1]["used"], false);
        let both = WindowsParams {
            choose: Some(1.into()),
            new: true,
        };
        assert!(session.windows(both).is_err());
    }

    #[test]
    fn a_window_only_opens_for_what_needs_one() {
        let session = session("opens");
        assert!(matches!(session.app(false), Err(CallError::NotRunning)));
        assert!(matches!(session.app(true), Err(CallError::Launch(_))));
    }

    #[test]
    fn an_agent_opens_no_more_windows_than_the_user_allows() {
        let session = session("limit");
        let new = || WindowsParams {
            choose: None,
            new: true,
        };
        let mut two = Settings::default();
        two.agents.max_windows = 2;
        session.settings.change(&Settings::default(), &two).unwrap();
        open(&session.windows, 1, "cow");
        // It may open one, but there is no program here to do so.
        assert!(matches!(session.windows(new()), Err(CallError::Launch(_))));
        open(&session.windows, 2, "bunny");
        assert!(matches!(
            session.windows(new()),
            Err(CallError::TooMany(2, 2))
        ));

        let damaged = format!("distill-mcp-damaged-{}.json", std::process::id());
        let damaged = env::temp_dir().join(damaged);
        std::fs::write(&damaged, "{").unwrap();
        let broken = Session {
            settings: SettingsFile::at(damaged),
            ..self::session("broken")
        };
        assert!(matches!(broken.app(false), Err(CallError::Settings(_))));

        let mut off = two.clone();
        off.agents.enabled = false;
        session.settings.change(&two, &off).unwrap();
        assert!(matches!(session.app(false), Err(CallError::TurnedOff)));
        assert!(matches!(
            session.windows(WindowsParams::default()),
            Err(CallError::TurnedOff)
        ));
    }

    #[test]
    fn a_window_that_another_agent_is_opening_counts() {
        let session = session("at-once");
        let mut one = Settings::default();
        one.agents.max_windows = 1;
        session.settings.change(&Settings::default(), &one).unwrap();
        // Another agent starts to open a window, which is not there yet.
        let opening = session.windows.lock_opening(Instant::now()).unwrap();
        assert!(session.windows.lock_opening(Instant::now()).is_err());
        std::thread::scope(|scope| {
            let new = WindowsParams {
                choose: None,
                new: true,
            };
            let second = scope.spawn(|| session.windows(new));
            std::thread::sleep(Duration::from_millis(200));
            assert!(!second.is_finished(), "it did not wait");
            open(&session.windows, 1, "cow");
            drop(opening);
            let second = second.join().unwrap();
            assert!(matches!(second, Err(CallError::TooMany(1, 1))));
        });
    }
}
