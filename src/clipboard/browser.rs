//! The clipboard in a browser. The browser copies and pastes with its own keys. In any other
//! case, it only gives the clipboard's content if the user allows it.

use bevy::tasks::{IoTaskPool, Task};
use js_sys::Reflect;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::KeyboardEvent;

use super::Contents;

/// Leaves the keys for copying, cutting and pasting to the browser. The app's window normally
/// keeps every key from the browser, so that a key like Ctrl+S does not act on the page. For
/// pasting, however, the browser itself must see the key, because it then tells the page about
/// the paste and gives it the content.
pub fn keep_clipboard_keys() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let keep = Closure::<dyn FnMut(KeyboardEvent)>::new(|event: KeyboardEvent| {
        if is_for_clipboard(&event) {
            event.stop_propagation();
        }
    });
    // Catch the key on its way down to the canvas, before the app's window takes it.
    let listening = window.add_event_listener_with_callback_and_bool(
        "keydown",
        keep.as_ref().unchecked_ref(),
        true,
    );
    if listening.is_err() {
        bevy::log::error!("Cannot leave the browser its keys to copy and paste.");
    }
    // Keep this for as long as the page is open.
    keep.forget();
}

fn is_for_clipboard(event: &KeyboardEvent) -> bool {
    if !(event.ctrl_key() || event.meta_key()) || event.alt_key() {
        return false;
    }
    let key = event.key();
    // If the keyboard layout has no Latin letters, a shortcut depends on the key's position.
    if key.is_ascii() {
        matches!(key.as_str(), "c" | "C" | "x" | "X" | "v" | "V")
    } else {
        matches!(event.code().as_str(), "KeyC" | "KeyX" | "KeyV")
    }
}

/// Reads the clipboard's text. If the browser asks the user for permission, this waits for it.
pub fn read() -> Task<Contents> {
    // Ask right away, because a browser only allows this shortly after a click.
    let reading = web_sys::window().and_then(|window| {
        let navigator = window.navigator();
        let clipboard = Reflect::get(&navigator, &"clipboard".into()).ok()?;
        // Calling a function that does not exist would stop the app. A page that is not served
        // securely has no clipboard, and an old browser may only be able to write to it.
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
