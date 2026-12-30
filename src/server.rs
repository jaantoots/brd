//! HTTP API + embedded web UI. See DESIGN.md "HTTP API".

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{FromRequest, Path, Query, Request, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};
use tokio_stream::wrappers::WatchStream;

use crate::sources::jira::Jira;
use crate::sources::{docs, sentry};
use crate::store::{self, Store};
use crate::{events, herdr, ops, review, sync};
use brd_model::review::{EditAt, Marking, Opened, Say, Talk};
use brd_model::*;

/// How often sources are read while a page is open or a session is on an item, and otherwise.
const SYNC_WATCHED: Duration = Duration::from_secs(60);
const SYNC_IDLE: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub struct AppState {
    store: Arc<Mutex<Store>>,
    changes: watch::Receiver<i64>,
    /// Wakes the sender: something was queued.
    wake: Arc<Notify>,
    pages: Arc<AtomicUsize>,
    /// Nothing is read from or sent to other hosts.
    offline: bool,
}

impl AppState {
    pub fn new(store: Arc<Mutex<Store>>, changes: watch::Receiver<i64>) -> Self {
        Self {
            store,
            changes,
            wake: Arc::default(),
            pages: Arc::default(),
            offline: false,
        }
    }
}

pub struct ApiError(StatusCode, String);

impl From<store::Error> for ApiError {
    fn from(e: store::Error) -> Self {
        let status = match &e {
            store::Error::BadRequest(_) => StatusCode::BAD_REQUEST,
            store::Error::NotFound(_) => StatusCode::NOT_FOUND,
            store::Error::Conflict(_) => StatusCode::CONFLICT,
            store::Error::Db(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError(status, e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

/// JSON body extractor whose rejections use the `{error}` shape.
pub struct Body<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(v)| Body(v))
            .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.body_text()))
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn run<T: Send + 'static>(
    st: &AppState,
    f: impl FnOnce(&mut Store) -> store::Result<T> + Send + 'static,
) -> ApiResult<T> {
    let store = st.store.clone();
    Ok(Json(
        blocking(move || f(&mut store.lock().expect("store lock"))).await??,
    ))
}

pub fn app(state: AppState) -> Router {
    let api = Router::new()
        .route("/boards", get(list_boards))
        .route("/boards/{slug}", get(view))
        .route("/boards/{slug}/items", post(create_item))
        .route("/boards/{slug}/sync", post(sync_now))
        .route("/boards/{slug}/people", get(people))
        .route("/items/{id}", get(detail).patch(patch_item))
        .route("/items/{id}/prompt", get(offer).post(prompt))
        .route("/items/{id}/{act}", post(item_act))
        .route("/prs/{owner}/{repo}/{number}", get(open_pr))
        .route("/prs/{owner}/{repo}/{number}/marks", post(mark_lines))
        .route("/prs/{owner}/{repo}/{number}/edit", post(edit))
        .route("/prs/{owner}/{repo}/{number}/talk", get(talk).post(say))
        .route("/prs/{owner}/{repo}/{number}/item", get(item_of))
        .route("/blobs/{owner}/{repo}/{sha}", get(blob))
        .route("/images/{name}", get(image))
        .route("/links/{id}", axum::routing::delete(remove_link))
        .route("/asks/{id}/answer", post(answer))
        .route("/ops/{id}/{act}", post(op_act))
        .route("/events", get(events))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "no such endpoint".into()) });
    Router::new()
        .nest("/api", api)
        .fallback(static_file)
        .layer(axum::middleware::from_fn(local_only))
        .with_state(state)
}

/// Refuse requests from other sites: a `Host` that isn't loopback (DNS rebinding), or an `Origin`
/// that isn't this server. This API can write to Jira and GitHub as you.
async fn local_only(req: Request, next: axum::middleware::Next) -> Response {
    match foreign(req.uri().path(), req.headers()) {
        Some(why) => ApiError(StatusCode::FORBIDDEN, why).into_response(),
        None => next.run(req).await,
    }
}

fn foreign(path: &str, headers: &header::HeaderMap) -> Option<String> {
    let get = |name| (headers.get(name)).map(|h| h.to_str().unwrap_or("?"));
    let host = get(header::HOST).unwrap_or("");
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    if !matches!(name, "localhost" | "127.0.0.1" | "::1") {
        return Some(format!("host '{host}' not allowed"));
    }
    // Browsers leave `Origin` off some requests, but say where every one comes from.
    let from = headers.get("sec-fetch-site").and_then(|h| h.to_str().ok());
    if path.starts_with("/api") && from.is_some_and(|f| !matches!(f, "same-origin" | "none")) {
        return Some("request from another site not allowed".into());
    }
    get(header::ORIGIN)
        .filter(|o| *o != format!("http://{host}"))
        .map(|o| format!("origin '{o}' not allowed"))
}

/// Serve on 127.0.0.1:`port`, pushing an SSE event whenever any writer (incl. the CLI) commits.
pub async fn serve(store: Store, port: u16, open: bool, offline: bool) -> anyhow::Result<()> {
    // Before anything is read or sent: the port being taken means another one does that.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let store = Arc::new(Mutex::new(store));
    let (tx, rx) = watch::channel(store.lock().expect("store lock").pulse()?);
    let state = AppState {
        offline,
        ..AppState::new(store.clone(), rx)
    };
    let polled = store.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tick.tick().await;
            let s = polled.clone();
            let latest =
                tokio::task::spawn_blocking(move || s.lock().expect("store lock").pulse()).await;
            if let Ok(Ok(n)) = latest {
                tx.send_if_modified(|cur| std::mem::replace(cur, n) != n);
            }
        }
    });
    if !offline {
        tokio::spawn(sender(state.clone()));
        tokio::spawn(reader(state.clone()));
        tokio::spawn(follower(state.clone()));
        tokio::spawn(teller(state.clone()));
    }

    let url = format!("http://{}", listener.local_addr()?);
    println!("brd serving {url}");
    if open {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = std::process::Command::new(opener).arg(&url).spawn();
    }
    axum::serve(listener, app(state)).await?;
    Ok(())
}

/// Sends queued writes as they come. The CLI queues without waking us, so look regularly too.
async fn sender(st: AppState) {
    loop {
        let store = st.store.clone();
        let done = tokio::task::spawn_blocking(move || ops::run_queued(&store)).await;
        if let Ok(Err(e)) = done {
            eprintln!("brd: writes: {e}");
        }
        tokio::select! {
            () = st.wake.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
}

/// Reads the sources on a clock, faster while someone wants to know.
async fn reader(st: AppState) {
    let mut last: Option<tokio::time::Instant> = None;
    loop {
        let claimed = || st.store.lock().expect("store lock").claimed();
        let every = if st.pages.load(Ordering::Relaxed) > 0 || claimed().unwrap_or(false) {
            SYNC_WATCHED
        } else {
            SYNC_IDLE
        };
        if last.is_none_or(|at| at.elapsed() >= every) {
            last = Some(tokio::time::Instant::now());
            let store = st.store.clone();
            let done = tokio::task::spawn_blocking(move || {
                let boards = store.lock().expect("store lock").list_boards(false)?;
                for b in boards {
                    if let Err(e) = sync::run(&store, &b.slug) {
                        eprintln!("brd: sync {}: {e}", b.slug);
                    }
                }
                store::Result::Ok(())
            })
            .await;
            if let Ok(Err(e)) = done {
                eprintln!("brd: sync: {e}");
            }
        } else if st.pages.load(Ordering::Relaxed) > 0 {
            let store = st.store.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let boards = store.lock().expect("store lock").list_boards(false)?;
                (boards.iter()).try_for_each(|b| sync::docs_only(&store, &b.slug))
            })
            .await;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Keeps count of what is left to review as PRs are pushed to. Apart from the reader, which
/// a slow fetch would hold up.
async fn follower(st: AppState) {
    let mut failed = HashMap::new();
    loop {
        let store = st.store.clone();
        let done = tokio::task::spawn_blocking(move || {
            let done = review::follow(&store, &mut failed);
            (done, failed)
        })
        .await;
        let Ok((done, still)) = done else { return };
        failed = still;
        if let Err(e) = done {
            eprintln!("brd: reviews: {e}");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Tells Codex sessions what happened. Claude Code runs `brd watch` for itself.
async fn teller(st: AppState) {
    let mut failed = HashMap::new();
    loop {
        let store = st.store.clone();
        let done = tokio::task::spawn_blocking(move || {
            let done = events::tell_codex(&store, &mut failed);
            (done, failed)
        })
        .await;
        let Ok((done, still)) = done else { return };
        failed = still;
        if let Err(e) = done {
            eprintln!("brd: events: {e}");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

type Flags = Query<HashMap<String, String>>;

fn flag(q: &HashMap<String, String>, key: &str) -> bool {
    q.get(key)
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | ""))
}

async fn list_boards(State(st): State<AppState>) -> ApiResult<Vec<BoardSummary>> {
    run(&st, |s| s.summaries()).await
}

async fn view(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Flags,
) -> ApiResult<BoardView> {
    let all = flag(&q, "all");
    run(&st, move |s| s.view(&slug, all)).await
}

async fn create_item(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Body(mut i): Body<NewItem>,
) -> ApiResult<Row> {
    i.links = blocking(move || i.links.iter().map(|u| sentry::upgrade(u)).collect()).await?;
    run(&st, move |s| {
        let id = s.create_item(&slug, i)?.id;
        s.row(id)
    })
    .await
}

async fn sync_now(State(st): State<AppState>, Path(slug): Path<String>) -> ApiResult<BoardView> {
    let store = st.store.clone();
    let view = blocking(move || {
        sync::run(&store, &slug)?;
        store.lock().expect("store lock").view(&slug, false)
    })
    .await??;
    Ok(Json(view))
}

/// People a ticket can be assigned to, from Jira.
async fn people(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Flags,
) -> ApiResult<Vec<Person>> {
    let query = q.get("q").cloned().unwrap_or_default();
    let store = st.store.clone();
    let found = blocking(move || {
        let board = {
            let s = store.lock().expect("store lock");
            s.filled(s.board(&slug)?)?
        };
        let Some(JiraSource {
            site,
            project: Some(project),
            ..
        }) = board.sources.jira
        else {
            return Ok(vec![]);
        };
        Jira::new(&site)
            .and_then(|j| j.people(&project, &query))
            .map_err(store::Error::BadRequest)
    })
    .await??;
    Ok(Json(found))
}

async fn detail(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Detail> {
    run(&st, move |s| s.detail(id)).await
}

async fn patch_item(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Body(p): Body<ItemPatch>,
) -> ApiResult<Row> {
    run(&st, move |s| {
        s.patch_item(id, p)?;
        s.row(id)
    })
    .await
}

/// Run something about an item in herdr. That takes seconds, so not while holding the store.
async fn in_herdr<T: Send + 'static>(
    st: &AppState,
    id: i64,
    f: impl FnOnce(&Row, &Board) -> Result<T, String> + Send + 'static,
) -> ApiResult<T> {
    let about = run(st, move |s| {
        // It can have become part of another item, on another board.
        let row = s.row(id)?;
        let board = s.board_of(&s.item(row.id)?)?;
        Ok((row, board))
    })
    .await;
    let Json((row, board)) = about?;
    let done = blocking(move || f(&row, &board)).await?;
    Ok(Json(done.map_err(store::Error::BadRequest)?))
}

async fn offer(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Launch> {
    in_herdr(&st, id, herdr::offer).await
}

async fn prompt(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Body(p): Body<Prompt>,
) -> ApiResult<()> {
    in_herdr(&st, id, move |r, b| herdr::launch(r, b, &p)).await
}

#[derive(Deserialize)]
struct Tell {
    text: String,
}

#[derive(Default, Deserialize)]
struct Ack {
    /// The mark to put back; absent acknowledges now.
    #[serde(default)]
    at: Option<String>,
}

async fn item_act(
    State(st): State<AppState>,
    Path((id, act)): Path<(i64, String)>,
    Body(body): Body<Value>,
) -> ApiResult<Value> {
    fn read<T: DeserializeOwned>(v: Value) -> store::Result<T> {
        serde_json::from_value(v).map_err(|e| store::Error::BadRequest(e.to_string()))
    }
    let writes = matches!(act.as_str(), "write" | "push" | "ticket" | "mark" | "draft");
    let out = match act.as_str() {
        "links" => {
            let mut l: NewLink = read(body)?;
            l.url = blocking(move || sentry::upgrade(&l.url)).await?;
            run(&st, move |s| Ok(json!(s.add_link(id, &l.url, l.label)?))).await
        }
        "priority" => {
            // The doc states it when there is one, and the ticket follows.
            let p: Priority = read(body)?;
            let r = run(&st, move |s| set_priority(s, id, p)).await;
            st.wake.notify_one();
            let Json((op, _)) = r?;
            return Ok(Json(json!({ "op": op })));
        }
        _ => {
            run(&st, move |s| match act.as_str() {
                "ack" => {
                    let at = store::now();
                    Ok(json!({ "prior": s.mark(id, Some(&at))? }))
                }
                "unack" => {
                    let a: Ack = read(body)?;
                    s.mark(id, a.at.as_deref())?;
                    Ok(Value::Null)
                }
                "tell" => {
                    let t: Tell = read(body)?;
                    s.say(id, &t.text).map(|()| Value::Null)
                }
                "release" => s.release(id).map(|()| Value::Null),
                "seen" => s.add_occurrence(id, read(body)?).map(|()| Value::Null),
                "ask" => Ok(json!(s.ask(id, read(body)?)?)),
                "write" => Ok(json!({ "op": s.enqueue(id, read(body)?)? })),
                "push" => Ok(json!({ "ops": push(s, id, &read(body)?)? })),
                "ticket" => Ok(json!({ "op": new_ticket(s, id, None)? })),
                "mark" => Ok(json!({ "ops": mark(s, id, &read(body)?)? })),
                "draft" => Ok(json!({ "ops": draft(s, id, &read(body)?)? })),
                _ => Err(store::Error::NotFound(format!("no action '{act}'"))),
            })
            .await
        }
    };
    if writes {
        st.wake.notify_one();
    }
    out
}

/// Queue the writes that bring an item's ticket in line with its doc and PRs.
pub fn push(s: &mut Store, id: i64, p: &PushRequest) -> store::Result<Vec<Op>> {
    let d = s.detail(id)?;
    let mut writes: Vec<Write> = d.row.drift.iter().filter_map(|x| x.fix.clone()).collect();
    if p.description {
        let Some(proj) = d.projection else {
            return Err(store::Error::BadRequest(format!(
                "{} has no doc with a ticket to push to",
                d.row.name()
            )));
        };
        if proj.unpushed {
            return Err(store::Error::Conflict(format!(
                "{}'s doc differs from what is on the git host, where its links go; push that first",
                d.row.name()
            )));
        }
        if !writes.iter().any(|w| matches!(w, Write::Description(_))) {
            writes.push(Write::Description(proj.want));
        }
        if proj.edited && !p.force {
            return Err(store::Error::Conflict(format!(
                "{}'s description in Jira isn't one brd wrote; look at the diff, then push with force",
                d.row.name()
            )));
        }
    }
    let mut out = vec![];
    for w in writes {
        out.extend(s.enqueue(id, w)?);
    }
    Ok(out)
}

/// Say that an item's PRs are ready for approval, or no longer: those named, or all that can be.
pub fn mark(s: &mut Store, id: i64, m: &MarkRequest) -> store::Result<Vec<Op>> {
    let why = "it is a draft, approved, not yours, or its repo doesn't use the label";
    write_on_prs(s, id, &m.prs, why, |p| {
        let name = (p.mark.clone()).filter(|_| p.pr.review != Review::Approved)?;
        Some(Write::Label(Labelling { name, on: m.on }))
    })
}

/// Make an item's PRs drafts, or take them out of draft: those named, or all of yours.
pub fn draft(s: &mut Store, id: i64, m: &MarkRequest) -> store::Result<Vec<Op>> {
    let (from, why) = match m.on {
        true => (PrState::Open, "it is a draft already, closed or not yours"),
        false => (PrState::Draft, "it isn't a draft, or not yours"),
    };
    write_on_prs(s, id, &m.prs, why, |p| {
        (p.mine && p.pr.state == from).then_some(Write::Draft(m.on))
    })
}

/// Queue a write on each PR that `write` gives one for, of those named or of all. `why` is said of a
/// named one that has none.
fn write_on_prs(
    s: &mut Store,
    id: i64,
    named: &[String],
    why: &str,
    write: impl Fn(&RowPr) -> Option<Write>,
) -> store::Result<Vec<Op>> {
    let row = s.row(id)?;
    let mut chosen: Vec<(PrId, Write)> = (row.prs.iter())
        .filter_map(|p| Some((p.pr.id(), write(p)?)))
        .collect();
    for key in named {
        if !chosen.iter().any(|(p, _)| p.key() == *key) {
            return Err(store::Error::BadRequest(format!(
                "{key} can't be changed: {why}"
            )));
        }
    }
    chosen.retain(|(p, _)| named.is_empty() || named.contains(&p.key()));
    let Some((_, first)) = chosen.first().cloned() else {
        return Err(store::Error::BadRequest(format!(
            "{} has no PR to change",
            row.name()
        )));
    };
    let mut ops = vec![];
    for (p, w) in &chosen {
        ops.extend(s.enqueue_on_pr(id, &p.key(), w.clone())?);
    }
    let prs: Vec<PrId> = chosen.into_iter().map(|(p, _)| p).collect();
    s.did(id, &store::said_of(&prs, &first))?;
    Ok(ops)
}

/// Create the ticket an item lacks, from its doc or its brief.
pub fn new_ticket(s: &mut Store, id: i64, parent: Option<String>) -> store::Result<Option<Op>> {
    let d = s.detail(id)?;
    if let (None, Some(k)) = (&d.row.key, d.doc.as_ref().and_then(|x| x.ticket.as_ref())) {
        return Err(store::Error::Conflict(format!(
            "the doc already names {k}, which isn't its own; correct that first"
        )));
    }
    let mut description = match &d.doc {
        Some(doc) => derive::project(doc),
        None => d.row.brief.clone(),
    };
    if d.doc.is_none() {
        if !d.row.seen.is_empty() {
            description.push_str("\n\n**Seen**\n");
            for o in &d.row.seen {
                let at = o.at.as_deref().unwrap_or_default();
                let place = o
                    .place
                    .as_deref()
                    .map(|p| format!(" {p}"))
                    .unwrap_or_default();
                let at = at.get(..16).unwrap_or(at).replace('T', " ");
                description.push_str(&format!("\n- {at}Z{place} {}", o.text));
            }
        }
        for l in d.row.links.iter().filter(|l| l.kind != "slack") {
            description.push_str(&format!("\n\n[{}]({})", l.text(), l.url));
        }
    }
    s.enqueue(
        id,
        Write::Create(NewTicket {
            title: d.row.title.clone(),
            issue_type: if d.doc.is_some() { "Task" } else { "Bug" }.into(),
            priority: d.row.priority,
            parent,
            description,
        }),
    )
}

/// Set a priority where it is stated: in the doc, and on the ticket that follows it.
pub fn set_priority(s: &mut Store, id: i64, p: Priority) -> store::Result<(Option<Op>, bool)> {
    let d = s.detail(id)?;
    let mut in_doc = false;
    if let Some(doc) = &d.doc {
        let field = s.rules(&s.board_of(&s.item(id)?)?)?.docs.priority;
        docs::set_front(&doc.root, &doc.path, &field, &p.name().to_lowercase(), true)
            .map_err(store::Error::BadRequest)?;
        s.learn_doc(Doc {
            priority: Some(p),
            ..doc.clone()
        })?;
        in_doc = true;
    }
    if d.row.key.is_none() {
        if in_doc {
            return Ok((None, true));
        }
        return Err(store::Error::BadRequest(
            "a local item has no priority: it has no ticket or doc to state it".into(),
        ));
    }
    Ok((s.enqueue(id, Write::Priority(p))?, in_doc))
}

type PrPath = Path<(String, String, u64)>;

fn pr_at((owner, repo, number): (String, String, u64)) -> Result<PrId, ApiError> {
    // They become part of a path on disk.
    let plain = |s: &str| {
        let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        !s.is_empty() && s.chars().all(ok) && !matches!(s, "." | "..")
    };
    if !plain(&owner) || !plain(&repo) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "not a repo".into()));
    }
    Ok(PrId {
        owner,
        repo,
        number,
    })
}

fn online(st: &AppState) -> Result<(), ApiError> {
    match st.offline {
        true => Err(ApiError(StatusCode::CONFLICT, "brd is offline".into())),
        false => Ok(()),
    }
}

async fn open_pr(
    State(st): State<AppState>,
    Path(at): PrPath,
    Query(q): Flags,
) -> ApiResult<Opened> {
    let id = pr_at(at)?;
    online(&st)?;
    let looking = !flag(&q, "ahead");
    let store = st.store.clone();
    Ok(Json(
        blocking(move || review::open(&store, &id, looking)).await??,
    ))
}

async fn item_of(State(st): State<AppState>, Path(at): PrPath) -> ApiResult<Option<(String, i64)>> {
    let id = pr_at(at)?;
    run(&st, move |s| s.item_of(&id)).await
}

async fn mark_lines(
    State(st): State<AppState>,
    Path(at): PrPath,
    Body(m): Body<Marking>,
) -> ApiResult<()> {
    let id = pr_at(at)?;
    run(&st, move |s| s.mark_lines(&id, &m)).await
}

async fn talk(State(st): State<AppState>, Path(at): PrPath) -> ApiResult<Talk> {
    let id = pr_at(at)?;
    online(&st)?;
    let read = blocking(move || review::talk::read(&id)).await?;
    Ok(Json(read.map_err(store::Error::BadRequest)?))
}

/// Say something on GitHub. Gives what is said there after it, if that can be read.
async fn say(
    State(st): State<AppState>,
    Path(at): PrPath,
    Body(what): Body<Say>,
) -> ApiResult<Option<Talk>> {
    let id = pr_at(at)?;
    online(&st)?;
    let said = blocking(move || review::talk::say(&id, &what)).await?;
    Ok(Json(said.map_err(store::Error::BadRequest)?))
}

async fn edit(
    State(st): State<AppState>,
    Path(at): PrPath,
    Body(to): Body<EditAt>,
) -> ApiResult<String> {
    let id = pr_at(at)?;
    let Json(pr) = run(&st, move |s| {
        let unread = || store::Error::NotFound(format!("{} hasn't been read", id.short()));
        s.pr(&id.key())?.ok_or_else(unread)
    })
    .await?;
    let done = blocking(move || review::editor::open(&pr, &to)).await?;
    Ok(Json(done.map_err(store::Error::BadRequest)?))
}

async fn image(State(st): State<AppState>, Path(name): Path<String>) -> Result<Response, ApiError> {
    let mime = mime_guess::from_path(&name).first_or_octet_stream();
    let bytes = blocking(move || review::html::image(&name, !st.offline))
        .await?
        .map_err(|e| ApiError(StatusCode::NOT_FOUND, e))?;
    let headers = [
        (header::CONTENT_TYPE, mime.as_ref().to_string()),
        (header::CACHE_CONTROL, "private, max-age=604800".into()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
    ];
    Ok((headers, bytes).into_response())
}

/// A file's text in colour. What a blob's hash names never changes.
async fn blob(
    State(st): State<AppState>,
    Path((owner, repo, sha)): Path<(String, String, String)>,
    Query(q): Flags,
) -> Result<Response, ApiError> {
    // Git gets one that isn't here from GitHub.
    online(&st)?;
    let id = pr_at((owner, repo, 0))?;
    let path = q.get("path").cloned().unwrap_or_default();
    let text = blocking(move || {
        let bytes = review::repo::blob(&review::repo::dir(&id), &sha)?;
        Ok(review::colour::text(&bytes, &path))
    })
    .await?
    .map_err(|e: String| ApiError(StatusCode::NOT_FOUND, e))?;
    let cache = [(header::CACHE_CONTROL, "private, max-age=604800")];
    Ok((cache, Json(text)).into_response())
}

async fn remove_link(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Link> {
    run(&st, move |s| s.remove_link(id)).await
}

#[derive(Deserialize)]
struct Answer {
    answer: String,
}

async fn answer(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Body(a): Body<Answer>,
) -> ApiResult<Ask> {
    run(&st, move |s| s.answer(id, &a.answer)).await
}

async fn op_act(
    State(st): State<AppState>,
    Path((id, act)): Path<(i64, String)>,
    Body(_): Body<Value>,
) -> ApiResult<Option<Op>> {
    let out = run(&st, move |s| match act.as_str() {
        "retry" => s.retry_op(id).map(Some),
        "drop" => s.drop_op(id).map(|()| None),
        "undo" => s.undo_op(id),
        _ => Err(store::Error::NotFound(format!("no action '{act}'"))),
    })
    .await;
    st.wake.notify_one();
    out
}

/// Counts an open page for as long as its event stream lives.
struct Page(Arc<AtomicUsize>);

impl Drop for Page {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn events(State(st): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    st.pages.fetch_add(1, Ordering::Relaxed);
    let page = Page(st.pages.clone());
    let stream = WatchStream::from_changes(st.changes).map(move |n| {
        let _open = &page;
        Ok(Event::default().event("change").data(n.to_string()))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(RustEmbed)]
#[folder = "web/dist/"]
#[allow_missing = true]
struct Assets;

const NOT_BUILT: &str = "<!doctype html><title>brd</title><p>The web UI is not built. \
Run <code>make build</code> (or <code>make web</code> and rebuild brd).</p>";

async fn static_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    if let Some(file) = Assets::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        // Every other file has a content hash in its name.
        let cache = if path == "index.html" {
            "no-cache"
        } else {
            "public, max-age=31536000, immutable"
        };
        return (
            [
                (header::CONTENT_TYPE, mime.as_ref().to_string()),
                (header::CACHE_CONTROL, cache.to_string()),
            ],
            file.data,
        )
            .into_response();
    }
    // Missing files 404; anything else is a client-side route.
    if path.rsplit('/').next().is_some_and(|seg| seg.contains('.')) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let html = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    match Assets::get("index.html") {
        Some(index) => (html, index.data).into_response(),
        None => (html, NOT_BUILT).into_response(),
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
