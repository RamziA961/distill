//! Recovery copies in a browser. They are stored in IndexedDB, the site's own database. A folder
//! is the common start of its files' keys. Each folder is held with a lock, which the browser
//! releases when the page is closed, reloaded or stops.

use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};

use async_channel::Sender;
use bevy::tasks::futures_lite::future::or;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{
    IdbDatabase, IdbKeyRange, IdbObjectStore, IdbOpenDbRequest, IdbRequest, IdbTransactionMode,
};

use crate::files::refused;

/// The name of the database, and of the part of it that has the copies.
const DATABASE: &str = "distill";
const COPIES: &str = "recovery";

/// The site's database.
#[derive(Clone)]
pub struct Place;

/// The folder of a copy. While this exists, no other page can use the folder.
pub struct Folder {
    name: String,
    /// Dropping this releases the lock.
    _held: Sender<()>,
}

impl Place {
    /// The user's database. Whether the browser provides one is only known once it is used.
    #[expect(clippy::unnecessary_wraps, reason = "on disk there may be none")]
    pub fn users() -> Option<Self> {
        Some(Self)
    }

    /// The names of the copies' folders.
    pub async fn names(&self) -> io::Result<Vec<String>> {
        let keys = look(|copies| copies.get_all_keys()).await?;
        let names: BTreeSet<String> = Array::from(&keys)
            .iter()
            .filter_map(|key| Some(key.as_string()?.split_once('/')?.0.to_string()))
            .collect();
        Ok(names.into_iter().collect())
    }

    /// Creates a new folder with the name `name`.
    pub async fn create(&self, name: &str) -> io::Result<Folder> {
        let folder = self.hold(name).await?;
        folder.ok_or_else(|| io::Error::other("another page holds it"))
    }

    /// Holds the folder with the name `name`. Returns `None` if another page is holding it.
    pub async fn hold(&self, name: &str) -> io::Result<Option<Folder>> {
        let held = lock(&format!("distill/{COPIES}/{name}"))
            .await
            .map_err(|error| refused(&error))?;
        Ok(held.map(|held| Folder {
            name: name.to_string(),
            _held: held,
        }))
    }
}

impl Folder {
    fn key(&self, file: &str) -> JsValue {
        format!("{}/{file}", self.name).into()
    }

    /// The content of the file `name`, if it exists.
    pub async fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let contents = look(|copies| copies.get(&self.key(name))).await?;
        Ok(contents.dyn_ref().map(Uint8Array::to_vec))
    }

    /// Writes the file `name`, either completely or not at all.
    pub async fn write(&self, name: &str, contents: &[u8]) -> io::Result<()> {
        let contents = Uint8Array::from(contents);
        change(|copies| copies.put_with_key(&contents, &self.key(name))).await
    }

    /// Removes the file `name`, if it exists.
    pub async fn remove_file(&self, name: &str) -> io::Result<()> {
        change(|copies| copies.delete(&self.key(name))).await
    }

    /// Removes the folder and everything in it. If this fails, it can be tried again.
    pub async fn remove(&self) -> io::Result<()> {
        change(|copies| {
            let all = IdbKeyRange::bound(&self.key(""), &self.key("\u{ffff}"))?;
            copies.delete(&all)
        })
        .await
    }

    /// Where the folder is, as text for the user.
    #[expect(clippy::unused_self, reason = "on disk each has its own")]
    pub fn place(&self) -> String {
        "this site's data in the browser".to_string()
    }
}

/// Returns `path` unchanged, because it is only a name here.
#[expect(clippy::unnecessary_wraps, reason = "on disk it can fail")]
pub fn in_full(path: &Path) -> io::Result<PathBuf> {
    Ok(path.to_path_buf())
}

/// Reads the copies with the request that `ask` makes.
async fn look(
    ask: impl FnOnce(&IdbObjectStore) -> Result<IdbRequest, JsValue>,
) -> io::Result<JsValue> {
    let work = async {
        let database = open().await?;
        let transaction = database.transaction_with_str(COPIES)?;
        answer(&ask(&transaction.object_store(COPIES)?)?).await
    };
    work.await.map_err(|error| refused(&error))
}

/// Changes the copies with the request that `ask` makes, and waits until the change has been
/// stored.
async fn change(
    ask: impl FnOnce(&IdbObjectStore) -> Result<IdbRequest, JsValue>,
) -> io::Result<()> {
    let work = async {
        let database = open().await?;
        let transaction =
            database.transaction_with_str_and_mode(COPIES, IdbTransactionMode::Readwrite)?;
        // Set this up before making the request, because the change may already be stored by the
        // time that the request is answered.
        let kept = Promise::new(&mut |resolve, reject| {
            transaction.set_oncomplete(Some(&resolve));
            transaction.set_onabort(Some(&reject));
        });
        ask(&transaction.object_store(COPIES)?)?;
        // This can fail, for example if there is not enough space.
        JsFuture::from(kept)
            .await
            .map_err(|_| transaction.error().map_or(JsValue::NULL, JsValue::from))
    };
    work.await.map(drop).map_err(|error| refused(&error))
}

/// Opens the database, and creates it the first time.
async fn open() -> Result<IdbDatabase, JsValue> {
    let window = web_sys::window().ok_or("there is no window")?;
    let factory = window
        .indexed_db()?
        .ok_or("it keeps no data for the page")?;
    let request: IdbOpenDbRequest = factory.open_with_u32(DATABASE, 1)?;
    let new = request.clone();
    let make = Closure::once(move || -> Result<(), JsValue> {
        let database: IdbDatabase = new.result()?.unchecked_into();
        database.create_object_store(COPIES)?;
        Ok(())
    });
    request.set_onupgradeneeded(Some(make.as_ref().unchecked_ref()));
    Ok(answer(&request).await?.unchecked_into())
}

/// Waits for `request`, and returns its result.
async fn answer(request: &IdbRequest) -> Result<JsValue, JsValue> {
    let done = Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    });
    match JsFuture::from(done).await {
        Ok(_) => request.result(),
        Err(_) => Err(request.error()?.map_or(JsValue::NULL, JsValue::from)),
    }
}

#[wasm_bindgen]
extern "C" {
    /// This is not in `web-sys` yet, but every browser with WebGPU has it.
    #[wasm_bindgen(catch, js_namespace = ["navigator", "locks"], js_name = request)]
    fn request_lock(name: &str, options: &Object, then: &Function) -> Result<Promise, JsValue>;
}

/// Holds the lock `name` until the returned sender is dropped. Returns `None` if something else
/// is holding it.
async fn lock(name: &str) -> Result<Option<Sender<()>>, JsValue> {
    let (held, dropped) = async_channel::bounded::<()>(1);
    let (tell, told) = async_channel::bounded(1);
    // The browser calls this with the lock, or with null. It keeps the lock until the returned
    // promise is done.
    let then = Closure::once_into_js(move |lock: JsValue| -> JsValue {
        _ = tell.try_send(!lock.is_null());
        if lock.is_null() {
            return JsValue::UNDEFINED;
        }
        future_to_promise(async move {
            _ = dropped.recv().await;
            Ok(JsValue::UNDEFINED)
        })
        .into()
    });
    let options = Object::new();
    Reflect::set(&options, &"ifAvailable".into(), &true.into())?;
    let request = request_lock(name, &options, then.unchecked_ref())?;
    let got = or(
        async { Ok(told.recv().await.unwrap_or(false)) },
        // This only finishes first if the request is refused.
        async { JsFuture::from(request).await.map(|_| false) },
    );
    Ok(got.await?.then_some(held))
}
