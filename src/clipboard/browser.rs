//! The clipboard in a browser, which copies and pastes on its own keys, and otherwise only
//! gives what is on it if the user lets it.

use bevy::tasks::{IoTaskPool, Task};
use js_sys::Reflect;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::KeyboardEvent;

use super::Contents;

/// Leaves the keys that copy, cut and paste to the browser. The app's window keeps every key
/// from it, for one like Ctrl+S not to act on the page, but it is the browser that then tells
/// the page of a paste, and what is pasted.
pub fn keep_clipboard_keys() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let keep = Closure::<dyn FnMut(KeyboardEvent)>::new(|event: KeyboardEvent| {
        if is_for_clipboard(&event) {
            event.stop_propagation();
        }
    });
    // On its way down to the canvas, before the app's window takes it.
    let listening = window.add_event_listener_with_callback_and_bool(
        "keydown",
        keep.as_ref().unchecked_ref(),
        true,
    );
    if listening.is_err() {
        bevy::log::error!("Cannot leave the browser its keys to copy and paste.");
    }
    // For as long as the page is open.
    keep.forget();
}

fn is_for_clipboard(event: &KeyboardEvent) -> bool {
    if !(event.ctrl_key() || event.meta_key()) || event.alt_key() {
        return false;
    }
    let key = event.key();
    // Where the layout has no Latin letters, a shortcut goes by where its key is.
    if key.is_ascii() {
        matches!(key.as_str(), "c" | "C" | "x" | "X" | "v" | "V")
    } else {
        matches!(event.code().as_str(), "KeyC" | "KeyX" | "KeyV")
    }
}

/// Reads its text, once the user lets it if the browser asks them.
pub fn read() -> Task<Contents> {
    // Asked for at once: a browser only allows it soon after a click.
    let reading = web_sys::window().and_then(|window| {
        let navigator = window.navigator();
        let clipboard = Reflect::get(&navigator, &"clipboard".into()).ok()?;
        // Calling what is not there would stop the app: a page not served securely has no
        // clipboard, and an old browser may only write to it.
        let readable =
            clipboard.is_object() && Reflect::has(&clipboard, &"readText".into()).unwrap_or(false);
        readable.then(|| navigator.clipboard().read_text())
    });
    IoTaskPool::get().spawn(async move {
        let reading = reading.ok_or("The browser does not let this page read it.")?;
        let text = JsFuture::from(reading).await;
        text.map(|text| text.as_string().unwrap_or_default())
            .map_err(|error| crate::files::refused(&error).to_string())
    })
}
