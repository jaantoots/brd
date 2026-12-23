//! Typed client for the brd HTTP API, live updates, and refetching queries.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};

use brd_model::*;
use gloo_net::http::{Method, RequestBuilder};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use wasm_bindgen::prelude::*;
use web_sys::{EventSource, MessageEvent};

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl ApiError {
    pub fn conflict(&self) -> bool {
        self.status == 409
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;

async fn send<T: DeserializeOwned>(
    method: Method,
    path: String,
    body: Option<&impl Serialize>,
) -> Result<T> {
    let failed = |status, message: String| ApiError { status, message };
    let req = RequestBuilder::new(&format!("/api{path}")).method(method);
    let req = match body {
        Some(b) => req.json(b),
        None => req.build(),
    }
    .map_err(|e| failed(0, e.to_string()))?;
    let unreachable = |_| failed(0, "Cannot reach brd server".into());
    let res = req.send().await.map_err(unreachable)?;
    let status = res.status();
    let text = res.text().await.map_err(unreachable)?;
    if !res.ok() {
        let error = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| Some(v.get("error")?.as_str()?.to_string()));
        return Err(failed(
            status,
            error.unwrap_or_else(|| format!("{status} {}", res.status_text())),
        ));
    }
    serde_json::from_str(&text).map_err(|e| failed(status, format!("Unexpected response: {e}")))
}

async fn get<T: DeserializeOwned>(path: String) -> Result<T> {
    send(Method::GET, path, None::<&()>).await
}

fn enc(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}

pub async fn boards(all: bool) -> Result<Vec<Board>> {
    get(format!("/boards{}", if all { "?all=1" } else { "" })).await
}

pub async fn create_board(b: &NewBoard) -> Result<Board> {
    send(Method::POST, "/boards".into(), Some(b)).await
}

pub async fn board(slug: String, deleted: bool) -> Result<BoardWithItems> {
    let query = if deleted { "?deleted=1" } else { "" };
    get(format!("/boards/{}{query}", enc(&slug))).await
}

pub async fn patch_board(slug: &str, p: &BoardPatch) -> Result<Board> {
    send(Method::PATCH, format!("/boards/{}", enc(slug)), Some(p)).await
}

pub async fn board_history(slug: String) -> Result<Vec<HistoryEntry>> {
    get(format!("/boards/{}/history", enc(&slug))).await
}

pub async fn board_activity(slug: String) -> Result<Vec<ActivityEntry>> {
    get(format!("/boards/{}/activity", enc(&slug))).await
}

pub async fn create_item(slug: &str, it: &NewItem) -> Result<Item> {
    send(
        Method::POST,
        format!("/boards/{}/items", enc(slug)),
        Some(it),
    )
    .await
}

/// `id` is the raw route segment; the server rejects anything that isn't an item id.
pub async fn item(id: String) -> Result<Item> {
    get(format!("/items/{}", enc(&id))).await
}

pub async fn patch_item(id: i64, p: &ItemPatch) -> Result<Item> {
    send(Method::PATCH, format!("/items/{id}"), Some(p)).await
}

pub async fn item_history(id: String) -> Result<Vec<HistoryEntry>> {
    get(format!("/items/{}/history", enc(&id))).await
}

pub async fn add_link(item_id: i64, l: &NewLink) -> Result<Link> {
    send(Method::POST, format!("/items/{item_id}/links"), Some(l)).await
}

pub async fn patch_link(id: i64, p: &LinkPatch) -> Result<Link> {
    send(Method::PATCH, format!("/links/{id}"), Some(p)).await
}

pub async fn remove_link(id: i64) -> Result<Link> {
    send(Method::DELETE, format!("/links/{id}"), None::<&()>).await
}

pub async fn parse_link(url: &str) -> Result<ParsedLink> {
    get(format!("/parse-link?url={}", enc(url))).await
}

// --- live updates -----------------------------------------------------------

/// Notifies on every new transaction, and on every (re)connect since changes made while
/// disconnected emit no event. All queries refetch on it.
static CHANGED: LazyLock<ArcTrigger> = LazyLock::new(ArcTrigger::new);
static CONNECTED: LazyLock<ArcRwSignal<bool>> = LazyLock::new(|| ArcRwSignal::new(false));

pub fn connected() -> bool {
    CONNECTED.get()
}

/// Open the shared event stream; it lives as long as the page and retries on its own.
pub fn start_events() {
    let es = EventSource::new("/api/events").expect("valid event stream URL");
    let on_open = Closure::<dyn Fn()>::new(|| {
        CONNECTED.set(true);
        CHANGED.notify();
    });
    let on_error = Closure::<dyn Fn()>::new(|| CONNECTED.set(false));
    let on_change = Closure::<dyn Fn(MessageEvent)>::new(|_| CHANGED.notify());
    es.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    es.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    es.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref())
        .expect("listen for change events");
    on_open.forget();
    on_error.forget();
    on_change.forget();
    std::mem::forget(es);
}

// --- queries ----------------------------------------------------------------

type Fetch<T> = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<T>>>> + Send + Sync>;

/// A GET that refetches on live updates and when a signal read by `fetch` changes.
/// `data` keeps the last good value while refetching and after an error.
pub struct Query<T: Send + Sync + 'static> {
    pub data: RwSignal<Option<T>>,
    pub error: RwSignal<Option<ApiError>>,
    fetch: StoredValue<Fetch<T>>,
    seq: StoredValue<u64>,
}

impl<T: Send + Sync + 'static> Clone for Query<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Send + Sync + 'static> Copy for Query<T> {}

impl<T: Send + Sync + 'static> Query<T> {
    pub fn new<F>(fetch: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<T>> + 'static,
    {
        let fetch: Fetch<T> = Arc::new(move || Box::pin(fetch()));
        let q = Self {
            data: RwSignal::new(None),
            error: RwSignal::new(None),
            fetch: StoredValue::new(fetch),
            seq: StoredValue::new(0),
        };
        Effect::new(move || {
            CHANGED.track();
            spawn_local(q.run());
        });
        q
    }

    /// Start a fetch now; the newest one wins. A no-op once the owning view is gone.
    fn run(self) -> impl Future<Output = ()> {
        let started = self.fetch.try_get_value().map(|fetch| {
            self.seq.update_value(|n| *n += 1);
            (fetch(), self.seq.get_value())
        });
        async move {
            let Some((response, seq)) = started else {
                return;
            };
            let result = response.await;
            if self.seq.try_get_value() != Some(seq) {
                return;
            }
            match result {
                Ok(v) => {
                    self.data.set(Some(v));
                    self.error.set(None);
                }
                Err(e) => self.error.set(Some(e)),
            }
        }
    }

    pub async fn refetched(self) {
        untrack(move || self.run()).await;
    }

    pub fn refetch(self) {
        spawn_local(self.refetched());
    }
}

impl<T: Send + Sync + 'static> Query<T> {
    /// The error to show in place of data: only when nothing has loaded yet.
    pub fn load_error(self) -> Option<String> {
        self.data
            .with(Option::is_none)
            .then(|| self.error.get().map(|e| e.to_string()))
            .flatten()
    }
}
