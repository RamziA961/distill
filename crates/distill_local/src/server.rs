//! The window's side of the connection: answers the requests of its clients. How a request is
//! carried out is up to the app.

use std::{io, sync::Arc, thread, time::Duration};

use distill_protocol::{Answer, REFUSED, Refusal, Request};
use distill_settings::SettingsPlace;

use crate::{
    connection::{Connection, Listening},
    settings::{AGENTS_OFF, SettingsFile},
};

/// JSON-RPC's error code for a message that is not a request.
const INVALID_REQUEST: i16 = -32600;

/// Answers all clients of `window` with what `answer` returns, for as long as the process runs.
/// While the user has turned off agents in `settings`, they are refused instead.
///
/// Each client has a thread of its own, as reading from a socket waits. A slow request therefore
/// only holds up the client that sent it.
pub fn serve(
    window: Listening,
    settings: Option<SettingsFile>,
    answer: impl Fn(Request) -> Answer + Send + Sync + 'static,
) {
    let answer = Arc::new(answer);
    thread::spawn(move || {
        loop {
            match window.accept() {
                Ok(client) => {
                    let (settings, answer) = (settings.clone(), answer.clone());
                    thread::spawn(move || serve_client(client, settings.as_ref(), &*answer));
                }
                // The client may have left again. Do not keep a core busy if this goes on.
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
    });
}

/// Answers the requests of `client` until it leaves.
fn serve_client(
    mut client: Connection,
    settings: Option<&SettingsFile>,
    answer: &impl Fn(Request) -> Answer,
) {
    loop {
        let answer = match client.receive::<Request>() {
            Ok(Some(_)) if turned_off(settings) => refusal(REFUSED, AGENTS_OFF.into()),
            Ok(Some(request)) => answer(request),
            Ok(None) => return,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                refusal(INVALID_REQUEST, error.to_string())
            }
            Err(_) => return,
        };
        if client.send(&answer).is_err() {
            return;
        }
    }
}

/// Whether the user has turned off agents. This is read for each request, so that it applies at
/// once. If the settings cannot be read, agents are off, because they may have been turned off.
fn turned_off(settings: Option<&SettingsFile>) -> bool {
    settings.is_some_and(|settings| {
        !settings
            .read()
            .is_ok_and(|settings| settings.agents.enabled)
    })
}

fn refusal(code: i16, message: String) -> Answer {
    Answer::Error(Refusal { code, message })
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::{Mutex, mpsc},
    };

    use distill_settings::Settings;
    use serde_json::{Value, json};

    use super::*;
    use crate::connection::{WindowId, Windows};

    const PATIENCE: Duration = Duration::from_secs(10);

    /// A window that is served, with a folder and settings of its own.
    struct Served {
        windows: Windows,
        settings: SettingsFile,
    }

    impl Served {
        fn new(test: &str, answer: impl Fn(Request) -> Answer + Send + Sync + 'static) -> Self {
            // Its path is short, as a socket's may not be long.
            let folder = format!("distill-{test}-{}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            _ = fs::remove_dir_all(&folder);
            let served = Self {
                windows: Windows::in_folder(folder.join("windows")),
                settings: SettingsFile::at(folder.join("settings.json")),
            };
            let window = served.windows.listen(WindowId::own()).unwrap();
            serve(window, Some(served.settings.clone()), answer);
            served
        }

        fn connect(&self) -> Connection {
            self.windows.connect(WindowId::own()).unwrap()
        }
    }

    fn request(method: &str) -> Request {
        Request {
            method: method.into(),
            params: None,
            folder: None,
        }
    }

    /// Answers with the name of the method.
    fn echo(request: Request) -> Answer {
        Answer::Result(json!(request.method))
    }

    fn ask(client: &mut Connection, message: &Value) -> Answer {
        client.send(message).unwrap();
        client.receive().unwrap().expect("the window answers")
    }

    fn code(answer: &Answer) -> i16 {
        match answer {
            Answer::Error(error) => error.code,
            Answer::Result(result) => panic!("{result}"),
        }
    }

    #[test]
    fn a_slow_request_does_not_hold_up_other_clients() {
        let (go_on, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let served = Served::new("slow", move |request| {
            if request.method == "slow" {
                wait.lock().unwrap().recv().unwrap();
            }
            echo(request)
        });
        let slow = served.connect();
        let slow = thread::spawn(move || slow.call(request("slow"), PATIENCE).unwrap());
        for _ in 0..3 {
            let answer = served.connect().call(request("quick"), PATIENCE).unwrap();
            assert_eq!(answer, Answer::Result(json!("quick")));
        }
        assert!(!slow.is_finished());
        go_on.send(()).unwrap();
        assert_eq!(slow.join().unwrap(), Answer::Result(json!("slow")));
    }

    #[test]
    fn a_message_that_is_no_request_is_refused_and_the_next_one_answered() {
        let served = Served::new("invalid", echo);
        let mut client = served.connect();
        for wrong in [json!("not a request"), json!({ "params": 1 })] {
            assert_eq!(code(&ask(&mut client, &wrong)), INVALID_REQUEST);
        }
        let answer = ask(&mut client, &json!({ "method": "a" }));
        assert_eq!(answer, Answer::Result(json!("a")));
    }

    #[test]
    fn turning_agents_off_and_on_applies_to_clients_that_are_connected() {
        let served = Served::new("off", echo);
        let mut client = served.connect();
        let mut ask = || ask(&mut client, &json!({ "method": "a" }));
        assert_eq!(ask(), Answer::Result(json!("a")));
        let on = Settings::default();
        let mut off = on.clone();
        off.agents.enabled = false;
        served.settings.change(&on, &off).unwrap();
        assert_eq!(code(&ask()), REFUSED);
        served.settings.change(&off, &on).unwrap();
        assert_eq!(ask(), Answer::Result(json!("a")));
    }

    #[test]
    fn a_client_that_leaves_before_its_answer_does_no_harm() {
        let (started, start) = mpsc::channel();
        let (go_on, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let served = Served::new("leaves", move |request| {
            if request.method == "slow" {
                started.send(()).unwrap();
                wait.lock().unwrap().recv().unwrap();
            }
            echo(request)
        });
        let mut leaving = served.connect();
        leaving.send(&request("slow")).unwrap();
        start.recv_timeout(PATIENCE).unwrap();
        drop(leaving);
        go_on.send(()).unwrap();
        let answer = served.connect().call(request("next"), PATIENCE).unwrap();
        assert_eq!(answer, Answer::Result(json!("next")));
    }
}
