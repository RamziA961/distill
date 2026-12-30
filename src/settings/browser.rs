//! The settings in a browser. They are in the small storage that it keeps for each website, which
//! all pages of the site share.

use std::io;

use distill_settings::{Change, SettingsPlace};
use wasm_bindgen::JsValue;

use crate::files::refused;

/// The name under which the settings are stored.
const NAME: &str = "distill-settings";

/// The site's storage. Whether the browser provides one is only known once it is used.
pub struct SiteStorage;

impl SettingsPlace for SiteStorage {
    fn text(&self) -> io::Result<Option<Vec<u8>>> {
        let text = storage()?.get_item(NAME).map_err(|error| refused(&error))?;
        Ok(text.map(String::into_bytes))
    }

    // The browser does not let another page use the storage before this is done.
    fn replace(&self, change: &Change) -> io::Result<Vec<u8>> {
        let text = change(self.text()?.as_deref())?;
        let stored = str::from_utf8(&text).map_err(io::Error::other)?;
        storage()?
            .set_item(NAME, stored)
            .map_err(|error| refused(&error))?;
        Ok(text)
    }
}

/// The storage, which the user may have turned off for the site.
fn storage() -> io::Result<web_sys::Storage> {
    let storage = web_sys::window().map_or(Ok(None), |window| window.local_storage());
    storage
        .and_then(|storage| storage.ok_or_else(|| JsValue::from("it keeps no data for the page")))
        .map_err(|error| refused(&error))
}
