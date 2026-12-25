//! Files in a browser: uploaded from the browser's own dialog, and downloaded to wherever it
//! keeps downloads.

use std::{
    io::{self, Cursor, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use bevy::{platform::time::Instant, tasks::IoTaskPool};
use js_sys::{Array, Promise, Uint8Array};
use rfd::AsyncFileDialog;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag, Event, HtmlAnchorElement, Url};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{Opened, Picking};

/// Has `dialog` ask for a file to upload.
pub fn pick_to_read(dialog: AsyncFileDialog) -> Picking<Opened> {
    let picked = dialog.pick_file();
    Picking(IoTaskPool::get().spawn(async move {
        let file = picked.await?;
        Some(Opened {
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

/// What went wrong, in the browser's words.
fn refused(error: &JsValue) -> io::Error {
    let message = match error.dyn_ref::<js_sys::Error>() {
        Some(error) => String::from(error.message()),
        None => error.as_string().unwrap_or_default(),
    };
    io::Error::other(format!("the browser refused: {message}"))
}

/// `name` at once: the browser decides where downloads go.
pub fn pick_to_write(_: AsyncFileDialog, name: String) -> Picking<PathBuf> {
    Picking(IoTaskPool::get().spawn(async { Some(name.into()) }))
}

/// No folder in particular, at once: the browser decides where downloads go.
pub fn pick_folder(_: AsyncFileDialog) -> Picking<PathBuf> {
    Picking(IoTaskPool::get().spawn(async { Some(PathBuf::new()) }))
}

/// Downloads `text` as the file `path`. A page is not told whether the download is then
/// cancelled.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
    download(&path.to_string_lossy(), text.as_bytes())
}

/// Shows `title` in the browser's tab, and while there are `unsaved` changes has the browser
/// ask before it is closed.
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

/// Where files written are, as the user is told it.
pub fn place(_: &Path) -> String {
    "In the browser's downloads".to_string()
}

/// How long the page may go without drawing while files are written.
const HELD_UP: Duration = Duration::from_millis(100);

/// What `item`, such as writing a file, gives for each number under `count`, in order. The
/// page draws and answers in between.
pub async fn each<T>(count: u32, item: impl Fn(u32) -> T) -> Vec<T> {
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

/// Gives the page a turn. A timer, as a page in the background draws no frames to wait for.
async fn let_page_draw() {
    let turn = Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            _ = window.set_timeout_with_callback(&resolve);
        }
    });
    _ = JsFuture::from(turn).await;
}

/// Files to download together: one as it is, and several as a zip named as the folder.
pub struct Folder {
    path: PathBuf,
    files: Mutex<Vec<(String, Vec<u8>)>>,
}

impl Folder {
    pub fn create(path: PathBuf) -> io::Result<Self> {
        Ok(Self {
            path,
            files: Mutex::default(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Adds the file `name` with what `write` puts in it.
    pub fn write(
        &self,
        name: &str,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut contents = Vec::new();
        write(&mut contents)?;
        let mut files = self.files.lock().expect("no writer panics");
        files.push((name.to_string(), contents));
        Ok(())
    }

    /// Downloads the files.
    pub fn finish(self) -> io::Result<()> {
        let files = self.files.into_inner().expect("no writer panics");
        if let [(name, contents)] = files.as_slice() {
            return download(name, contents);
        }
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        // Images are compressed already.
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, contents) in files {
            zip.start_file(name, options)?;
            zip.write_all(&contents)?;
        }
        let name = self.path.file_name().unwrap_or("distill".as_ref());
        let name = format!("{}.zip", name.to_string_lossy());
        download(&name, zip.finish()?.get_ref())
    }
}

/// How long the browser is given to take a download up, in milliseconds.
const TAKEN_UP: i32 = 60_000;

/// Has the browser download `contents` as the file `name`.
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
        // The contents are held for as long as the URL is.
        let forget = Closure::once_into_js(move || Url::revoke_object_url(&url));
        window.set_timeout_with_callback_and_timeout_and_arguments_0(
            forget.unchecked_ref(),
            TAKEN_UP,
        )?;
        Ok(())
    };
    start().map_err(|error| refused(&error))
}
