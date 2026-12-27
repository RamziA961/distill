//! Files in a browser. They are uploaded with the browser's own dialog, and downloaded to
//! wherever the browser stores downloads.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use bevy::{platform::time::Instant, tasks::IoTaskPool};
use js_sys::{Array, Promise, Uint8Array};
use rfd::AsyncFileDialog;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag, Event, HtmlAnchorElement, Url};
use web_time::SystemTime;

use super::Picking;

/// A file that was picked for reading. It is uploaded when it is picked. Saving in the app does
/// not change it, because that is a download.
pub struct Picked {
    pub path: PathBuf,
    contents: io::Result<Vec<u8>>,
}

impl Picked {
    /// The file's content.
    pub fn read(self) -> io::Result<Vec<u8>> {
        self.contents
    }
}

/// Uses `dialog` to ask for a file to upload.
pub fn pick_to_read(dialog: AsyncFileDialog) -> Picking<Picked> {
    let picked = dialog.pick_file();
    Picking(IoTaskPool::get().spawn(async move {
        let file = picked.await?;
        Some(Picked {
            path: file.file_name().into(),
            contents: read(file.inner()).await,
        })
    }))
}

async fn read(file: &Blob) -> io::Result<Vec<u8>> {
    let contents = JsFuture::from(file.array_buffer()).await;
    contents
        .map(|contents| Uint8Array::new(&contents).to_vec())
        .map_err(|error| refused(&error))
}

/// Converts the browser's error, with its own message.
pub fn refused(error: &JsValue) -> io::Error {
    let message = match error.dyn_ref::<js_sys::Error>() {
        Some(error) => String::from(error.message()),
        None => error.as_string().unwrap_or_default(),
    };
    io::Error::other(format!("the browser refused: {message}"))
}

/// This is not known in a browser, which does not tell a page about the files downloaded from
/// it. A download also never overwrites them.
pub fn is_written_since(_: &Path, _: SystemTime) -> bool {
    false
}

/// Returns `name` right away, because the browser decides where downloads go.
pub fn pick_to_write(_: AsyncFileDialog, name: String) -> Picking<PathBuf> {
    Picking(IoTaskPool::get().spawn(async { Some(name.into()) }))
}

/// Downloads `contents` as the file `path`. If the user then cancels the download, the page is
/// not told.
pub fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    download(&path.to_string_lossy(), contents)
}

/// Shows `title` in the browser's tab. While there are `unsaved` changes, the browser asks
/// before the tab is closed.
pub fn show_in_tab(title: &str, unsaved: bool) {
    thread_local! {
        static ASK: Closure<dyn FnMut(Event)> = Closure::new(|event: Event| event.prevent_default());
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    if let Some(document) = window.document() {
        document.set_title(title);
    }
    ASK.with(|ask| {
        window.set_onbeforeunload(unsaved.then(|| ask.as_ref().unchecked_ref()));
    });
}

/// Where the written files are, as text for the user.
pub fn place(_: &Path) -> String {
    "In the browser's downloads".to_string()
}

/// How long the page may go without drawing while files are being written.
const HELD_UP: Duration = Duration::from_millis(100);

/// Calls `item`, which may for example write a file, for each number below `count`. Returns the
/// results in order. In between, the page can draw and respond.
pub async fn each_while_drawing<T>(count: u32, item: impl Fn(u32) -> T) -> Vec<T> {
    let mut results = Vec::new();
    let mut drawn = Instant::now();
    for i in 0..count {
        results.push(item(i));
        if drawn.elapsed() > HELD_UP {
            let_page_draw().await;
            drawn = Instant::now();
        }
    }
    results
}

/// Lets the page do other work. This uses a timer, because a page in the background does not
/// draw any frames to wait for.
async fn let_page_draw() {
    let turn = Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            _ = window.set_timeout_with_callback(&resolve);
        }
    });
    _ = JsFuture::from(turn).await;
}

/// Files that are downloaded one by one. In a browser, a folder is nothing more than its path.
pub struct Folder(PathBuf);

impl Folder {
    pub fn create(path: PathBuf) -> io::Result<Self> {
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Downloads the file `name`, with the content that `write` produces.
    pub fn write(
        &self,
        name: &str,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut contents = Vec::new();
        write(&mut contents)?;
        download(name, &contents)
    }
}

/// How long the browser gets to start a download, in milliseconds.
const TAKEN_UP: i32 = 60_000;

/// Makes the browser download `contents` as the file `name`.
fn download(name: &str, contents: &[u8]) -> io::Result<()> {
    let start = || -> Result<(), JsValue> {
        let window = web_sys::window().ok_or("there is no window")?;
        let document = window.document().ok_or("there is no page")?;
        let options = BlobPropertyBag::new();
        options.set_type("application/octet-stream");
        let parts = Array::of1(&Uint8Array::from(contents));
        let blob = Blob::new_with_u8_array_sequence_and_options(&parts, &options)?;
        let url = Url::create_object_url_with_blob(&blob)?;
        let link: HtmlAnchorElement = document.create_element("a")?.unchecked_into();
        link.set_href(&url);
        link.set_download(name);
        link.click();
        // The content stays in memory for as long as the URL exists.
        let forget = Closure::once_into_js(move || Url::revoke_object_url(&url));
        window.set_timeout_with_callback_and_timeout_and_arguments_0(
            forget.unchecked_ref(),
            TAKEN_UP,
        )?;
        Ok(())
    };
    start().map_err(|error| refused(&error))
}
