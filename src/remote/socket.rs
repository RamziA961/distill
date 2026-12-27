//! Takes the requests of clients from the window's local socket to Bevy's remote protocol, and
//! the answers back. Bevy's own way to do this is HTTP, which any web page that is open on this
//! computer could reach.

use std::thread;

use bevy::prelude::*;
use bevy_remote::{BrpMessage, BrpSender, error_codes};
use distill_protocol::connection::{
    Answer, Connection, Listed, Listening, Refusal, Request, WindowId, Windows,
};

/// The start of the names of the methods that clients can call. Bevy's own methods can change
/// anything in the app and do not start with this.
const METHODS: &str = "distill/";

pub struct SocketPlugin {
    /// Where the window can be found, if the platform has a place for this.
    pub windows: Option<Windows>,
}

/// Keeps the window in the list that clients see for as long as the app runs.
#[derive(Resource)]
struct InList(#[expect(dead_code, reason = "it is only dropped")] Listed);

impl Plugin for SocketPlugin {
    fn build(&self, app: &mut App) {
        let Some(windows) = self.windows.clone() else {
            warn!("Agents cannot connect, because there is no folder for the window's socket.");
            return;
        };
        // `BrpSender` is there from `PreStartup` on.
        app.add_systems(
            Startup,
            move |sender: Res<BrpSender>, mut commands: Commands| match windows
                .listen(WindowId::own())
            {
                Ok(window) => {
                    commands.insert_resource(InList(window.listed()));
                    listen(window, &sender);
                }
                // The app works without it.
                Err(error) => warn!("Agents cannot connect: {error}"),
            },
        );
    }
}

/// Serves clients on threads of their own, as reading from a socket waits.
fn listen(window: Listening, sender: &BrpSender) {
    let sender = (**sender).clone();
    thread::spawn(move || {
        loop {
            match window.accept() {
                Ok(client) => {
                    let sender = sender.clone();
                    thread::spawn(move || serve(client, &sender));
                }
                Err(error) => {
                    warn!("A client could not connect: {error}");
                    // Do not keep a core busy if this goes on.
                    thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    });
}

/// Answers the requests of `client` until it leaves.
fn serve(mut client: Connection, sender: &async_channel::Sender<BrpMessage>) {
    loop {
        let answer = match client.receive::<Request>() {
            Ok(Some(request)) => answer(request, sender),
            Ok(None) => return,
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                refusal(error_codes::INVALID_REQUEST, error.to_string())
            }
            Err(_) => return,
        };
        if client.send(&answer).is_err() {
            return;
        }
    }
}

/// Has the app carry out `request`, which it does in its next frame.
fn answer(request: Request, sender: &async_channel::Sender<BrpMessage>) -> Answer {
    let method = request.method.clone();
    if !method.starts_with(METHODS) {
        return refusal(
            error_codes::METHOD_NOT_FOUND,
            format!("There is no method {method}."),
        );
    }
    // Bevy passes only the parameters on, and the client's folder has to get there too.
    let Ok(request) = serde_json::to_value(request) else {
        return refusal(
            error_codes::INTERNAL_ERROR,
            "It could not be passed on.".into(),
        );
    };
    let (answered, answer) = async_channel::bounded(1);
    let message = BrpMessage {
        method,
        params: Some(request),
        sender: answered,
    };
    let answer = match sender.send_blocking(message) {
        Ok(()) => answer.recv_blocking().ok(),
        Err(_) => None,
    };
    match answer {
        Some(Ok(result)) => Answer::Result(result),
        Some(Err(error)) => refusal(error.code, error.message),
        None => refusal(error_codes::INTERNAL_ERROR, "The app is closing.".into()),
    }
}

fn refusal(code: i16, message: String) -> Answer {
    Answer::Error(Refusal { code, message })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy_remote::RemotePlugin;
    use distill_protocol::method;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_client_calls_distills_methods_and_no_others() {
        let folder = std::env::temp_dir().join(format!("distill-app-{}", std::process::id()));
        let windows = Windows::in_folder(folder);
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            RemotePlugin::default().with_method_main(
                method::STATUS,
                |In(request): In<Option<serde_json::Value>>| {
                    Ok(json!({ "asked": request.unwrap()["params"] }))
                },
            ),
            SocketPlugin {
                windows: Some(windows.clone()),
            },
        ));
        app.update();
        assert_eq!(windows.open().unwrap(), [WindowId::own()]);

        let client = thread::spawn({
            let windows = windows.clone();
            move || {
                ["distill/status", "distill/nope", "world.query"].map(|method| {
                    let request = Request {
                        method: method.into(),
                        params: Some(json!(1)),
                        folder: None,
                    };
                    let window = windows.connect(WindowId::own()).unwrap();
                    window.call(request, Duration::from_secs(10)).unwrap()
                })
            }
        });
        while !client.is_finished() {
            app.update();
        }
        let [status, unknown, bevys] = client.join().unwrap();
        assert_eq!(status, Answer::Result(json!({ "asked": 1 })));
        for answer in [unknown, bevys] {
            let Answer::Error(error) = answer else {
                panic!("{answer:?}");
            };
            assert_eq!(error.code, error_codes::METHOD_NOT_FOUND);
        }

        drop(app);
        assert_eq!(windows.open().unwrap(), []);
    }
}
