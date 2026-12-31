//! Typed client for the brd HTTP API and its live event stream.

use std::fmt;

use brd_model::review::{EditAt, Marking, Opened, Say, Talk, Text};
use brd_model::*;
use gloo_net::http::{Method, RequestBuilder};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use web_sys::{EventSource, MessageEvent};

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError(pub String);

const SILENT: &str = "brd isn't answering";

impl ApiError {
    /// Nothing answered, so it may be tried again.
    pub fn unreachable(&self) -> bool {
        self.0 == SILENT
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;

async fn send<T: DeserializeOwned>(
    method: Method,
    path: String,
    body: Option<&impl Serialize>,
) -> Result<T> {
    let req = RequestBuilder::new(&format!("/api{path}")).method(method);
    let req = match body {
        Some(b) => req.json(b),
        None => req.build(),
    }
    .map_err(|e| ApiError(e.to_string()))?;
    let unreachable = |_| ApiError(SILENT.into());
    let res = req.send().await.map_err(unreachable)?;
    let text = res.text().await.map_err(unreachable)?;
    if !res.ok() {
        let said = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| Some(v.get("error")?.as_str()?.to_string()));
        return Err(ApiError(said.unwrap_or_else(|| {
            format!("{} {}", res.status(), res.status_text())
        })));
    }
    serde_json::from_str(&text).map_err(|e| ApiError(format!("unexpected response: {e}")))
}

async fn get<T: DeserializeOwned>(path: String) -> Result<T> {
    send(Method::GET, path, None::<&()>).await
}

async fn post<T: DeserializeOwned>(path: String, body: &impl Serialize) -> Result<T> {
    send(Method::POST, path, Some(body)).await
}

/// The part of an action's reply that `name` holds.
fn part<T: DeserializeOwned>(mut v: Value, name: &str) -> Result<T> {
    serde_json::from_value(v[name].take())
        .map_err(|e| ApiError(format!("unexpected response: {e}")))
}

pub fn enc(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}

pub async fn boards() -> Result<Vec<BoardSummary>> {
    get("/boards".into()).await
}

/// The board with everything on it, closed and set aside included.
pub async fn view(slug: &str) -> Result<BoardView> {
    get(format!("/boards/{}?all=1", enc(slug))).await
}

pub async fn people(slug: &str, q: &str) -> Result<Vec<Person>> {
    get(format!("/boards/{}/people?q={}", enc(slug), enc(q))).await
}

pub async fn sync(slug: &str) -> Result<Value> {
    post(format!("/boards/{}/sync", enc(slug)), &json!({})).await
}

pub async fn detail(id: i64) -> Result<Detail> {
    get(format!("/items/{id}")).await
}

pub async fn create(slug: &str, new: &NewItem) -> Result<Row> {
    post(format!("/boards/{}/items", enc(slug)), new).await
}

pub async fn patch(id: i64, p: &ItemPatch) -> Result<Row> {
    send(Method::PATCH, format!("/items/{id}"), Some(p)).await
}

/// Put aside what no agent has been told.
pub async fn untell(id: i64) -> Result<Value> {
    post(format!("/items/{id}/untell"), &json!({})).await
}

pub async fn release(id: i64) -> Result<Value> {
    post(format!("/items/{id}/release"), &json!({})).await
}

pub async fn link(id: i64, url: &str) -> Result<Link> {
    let link = NewLink {
        url: url.into(),
        label: None,
    };
    post(format!("/items/{id}/links"), &link).await
}

pub async fn unlink(link: i64) -> Result<Link> {
    send(Method::DELETE, format!("/links/{link}"), None::<&()>).await
}

pub async fn write(id: i64, w: &Write) -> Result<Option<Op>> {
    part(post(format!("/items/{id}/write"), w).await?, "op")
}

/// Set where it is stated: the doc when there is one, and the ticket.
pub async fn priority(id: i64, p: Priority) -> Result<Value> {
    post(format!("/items/{id}/priority"), &p).await
}

pub async fn push(id: i64, p: &PushRequest) -> Result<Vec<Op>> {
    part(post(format!("/items/{id}/push"), p).await?, "ops")
}

pub async fn mark(id: i64, m: &MarkRequest) -> Result<Vec<Op>> {
    part(post(format!("/items/{id}/mark"), m).await?, "ops")
}

pub async fn draft(id: i64, m: &MarkRequest) -> Result<Vec<Op>> {
    part(post(format!("/items/{id}/draft"), m).await?, "ops")
}

pub async fn ticket(id: i64) -> Result<Option<Op>> {
    part(post(format!("/items/{id}/ticket"), &json!({})).await?, "op")
}

pub async fn answer(ask: i64, text: &str) -> Result<Ask> {
    post(format!("/asks/{ask}/answer"), &json!({ "answer": text })).await
}

/// Say something to the agent on an item.
pub async fn tell(id: i64, text: &str) -> Result<()> {
    post(format!("/items/{id}/tell"), &json!({ "text": text })).await
}

/// The agents that can be started on an item, and where.
pub async fn launch(id: i64) -> Result<Launch> {
    get(format!("/items/{id}/prompt")).await
}

/// Start the reviewer on an item. How it goes is in the item's detail.
pub async fn judge(id: i64, with: Reviewer) -> Result<i64> {
    post(format!("/items/{id}/judge"), &Judge { with }).await
}

/// Start one. Answers once it runs.
pub async fn prompt(id: i64, p: &Prompt) -> Result<()> {
    post(format!("/items/{id}/prompt"), p).await
}

fn pr_path(id: &PrId) -> String {
    format!("/prs/{}/{}/{}", enc(&id.owner), enc(&id.repo), id.number)
}

/// Read a PR's code. Not `looking`: ahead of time, so it isn't seen yet.
pub async fn open_pr(id: &PrId, looking: bool) -> Result<Opened> {
    let ahead = if looking { "" } else { "?ahead=1" };
    get(format!("{}{ahead}", pr_path(id))).await
}

/// The board and item that show a PR.
pub async fn item_of(id: &PrId) -> Result<Option<(String, i64)>> {
    get(format!("{}/item", pr_path(id))).await
}

pub async fn mark_lines(id: &PrId, m: &Marking) -> Result<()> {
    post(format!("{}/marks", pr_path(id)), m).await
}

pub async fn talk(id: &PrId) -> Result<Talk> {
    get(format!("{}/talk", pr_path(id))).await
}

/// Gives the talk after it, unless only reading that failed.
pub async fn say(id: &PrId, what: &Say) -> Result<Option<Talk>> {
    post(format!("{}/talk", pr_path(id)), what).await
}

/// Open a line in your editor; tells in which checkout.
pub async fn edit(id: &PrId, at: &EditAt) -> Result<String> {
    post(format!("{}/edit", pr_path(id)), at).await
}

pub async fn text(id: &PrId, sha: &str, path: &str) -> Result<Text> {
    let (owner, repo) = (enc(&id.owner), enc(&id.repo));
    get(format!("/blobs/{owner}/{repo}/{sha}?path={}", enc(path))).await
}

/// `retry`, `drop` or `undo`.
pub async fn op(id: i64, act: &str) -> Result<Option<Op>> {
    post(format!("/ops/{id}/{act}"), &json!({})).await
}

/// Open the event stream; it lives as long as the page and reconnects on its own. `changed` also
/// runs on every (re)connect, since changes made while disconnected emit no event.
pub fn listen(changed: impl Fn() + 'static, connected: impl Fn(bool) + 'static) {
    let es = EventSource::new("/api/events").expect("valid event stream URL");
    let connected = std::rc::Rc::new(connected);
    let changed = std::rc::Rc::new(changed);
    let on_open = Closure::<dyn Fn()>::new({
        let (connected, changed) = (connected.clone(), changed.clone());
        move || {
            connected(true);
            changed();
        }
    });
    let on_error = Closure::<dyn Fn()>::new(move || connected(false));
    let on_change = Closure::<dyn Fn(MessageEvent)>::new(move |_| changed());
    es.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    es.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    es.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref())
        .expect("listen for change events");
    on_open.forget();
    on_error.forget();
    on_change.forget();
    std::mem::forget(es);
}
