//! The settings in a browser. They are in the small storage that it keeps for each website, which
//! all pages of the site share.

use std::io;

use distill_settings::{Settings, Stored};
use wasm_bindgen::JsValue;
use web_sys::Storage;

use crate::files::refused;

/// The name under which the settings are stored.
const NAME: &str = "distill-settings";

/// The site's storage.
#[derive(Clone)]
pub struct Place;

impl Place {
    /// The user's storage. Whether the browser provides one is only known once it is used.
    #[expect(clippy::unnecessary_wraps, reason = "on disk there may be none")]
    pub fn users() -> Option<Self> {
        Some(Self)
    }

    /// The settings, which are the defaults until they are first written.
    pub fn read(&self) -> io::Result<Settings> {
        let text = text(&storage()?)?;
        Stored::read(text.as_deref().map(str::as_bytes))?.settings()
    }

    /// Saves what differs between `before` and `after`, and returns the settings as they are
    /// then. See [`Stored::changed`] for what happens to the rest.
    pub fn change(&self, before: &Settings, after: &Settings) -> io::Result<Settings> {
        let storage = storage()?;
        let text = text(&storage)?;
        let stored = Stored::changed(text.as_deref().map(str::as_bytes), before, after)?;
        let text = String::from_utf8(stored.text()?).map_err(io::Error::other)?;
        storage
            .set_item(NAME, &text)
            .map_err(|error| refused(&error))?;
        stored.settings()
    }
}

/// The storage, which the user may have turned off for the site.
fn storage() -> io::Result<Storage> {
    let storage = web_sys::window().map_or(Ok(None), |window| window.local_storage());
    storage
        .and_then(|storage| storage.ok_or_else(|| JsValue::from("it keeps no data for the page")))
        .map_err(|error| refused(&error))
}

/// What is stored, if there is anything.
fn text(storage: &Storage) -> io::Result<Option<String>> {
    storage.get_item(NAME).map_err(|error| refused(&error))
}
