//! HTTP API + embedded web UI. See DESIGN.md "HTTP API".

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{FromRequest, Path, Query, Request, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use rust_embed::RustEmbed;
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::sync::watch;
use tokio_stream::wrappers::WatchStream;

use crate::store::{self, Store};
use brd_model::*;

#[derive(Clone)]
pub struct AppState {
    store: Arc<Mutex<Store>>,
    changes: watch::Receiver<i64>,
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

fn parse_id(s: &str) -> Result<i64, ApiError> {
    s.parse()
        .map_err(|_| ApiError(StatusCode::BAD_REQUEST, format!("invalid id '{s}'")))
}

fn flag(q: &HashMap<String, String>, key: &str) -> bool {
    q.get(key)
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes" | ""))
}

async fn run<T: Send + 'static>(
    st: &AppState,
    f: impl FnOnce(&mut Store) -> store::Result<T> + Send + 'static,
) -> ApiResult<T> {
    let store = st.store.clone();
    let out = tokio::task::spawn_blocking(move || f(&mut store.lock().expect("store lock")))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(out))
}

pub fn app(store: Arc<Mutex<Store>>, changes: watch::Receiver<i64>) -> Router {
    let api = Router::new()
        .route("/boards", get(list_boards).post(create_board))
        .route("/boards/{slug}", get(get_board).patch(patch_board))
        .route("/boards/{slug}/history", get(board_history))
        .route("/boards/{slug}/activity", get(board_activity))
        .route("/boards/{slug}/items", axum::routing::post(create_item))
        .route("/items/{id}", get(get_item).patch(patch_item))
        .route("/items/{id}/history", get(item_history))
        .route("/items/{id}/links", axum::routing::post(add_link))
        .route("/links/{id}", patch(patch_link).delete(remove_link))
        .route("/parse-link", get(parse_link))
        .route("/events", get(events))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "no such endpoint".into()) });
    Router::new()
        .nest("/api", api)
        .fallback(static_file)
        .layer(axum::middleware::from_fn(local_host_only))
        .with_state(AppState { store, changes })
}

/// Reject requests whose Host isn't loopback, so a web page can't reach the API via DNS rebinding.
async fn local_host_only(req: Request, next: axum::middleware::Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    if matches!(name, "localhost" | "127.0.0.1" | "::1") {
        next.run(req).await
    } else {
        ApiError(StatusCode::FORBIDDEN, format!("host '{host}' not allowed")).into_response()
    }
}

/// Serve on 127.0.0.1:`port`, pushing an SSE event whenever any writer (incl. the CLI) commits.
pub async fn serve(store: Store, port: u16, open: bool) -> anyhow::Result<()> {
    let store = Arc::new(Mutex::new(store));
    let (tx, rx) = watch::channel(store.lock().expect("store lock").max_txn()?);
    let poll_store = store.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            let s = poll_store.clone();
            let latest =
                tokio::task::spawn_blocking(move || s.lock().expect("store lock").max_txn()).await;
            if let Ok(Ok(id)) = latest {
                tx.send_if_modified(|cur| std::mem::replace(cur, id) != id);
            }
        }
    });

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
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
    axum::serve(listener, app(store, rx)).await?;
    Ok(())
}

async fn list_boards(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Vec<Board>> {
    let all = flag(&q, "all");
    run(&st, move |s| s.list_boards(all)).await
}

async fn create_board(State(st): State<AppState>, Body(b): Body<NewBoard>) -> ApiResult<Board> {
    run(&st, move |s| s.create_board(b)).await
}

async fn get_board(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<BoardWithItems> {
    let deleted = flag(&q, "deleted");
    run(&st, move |s| s.board_with_items(&slug, deleted)).await
}

async fn patch_board(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Body(p): Body<BoardPatch>,
) -> ApiResult<Board> {
    run(&st, move |s| s.patch_board(&slug, p)).await
}

async fn board_history(
    State(st): State<AppState>,
    Path(slug): Path<String>,
) -> ApiResult<Vec<HistoryEntry>> {
    run(&st, move |s| s.board_history(&slug)).await
}

async fn board_activity(
    State(st): State<AppState>,
    Path(slug): Path<String>,
) -> ApiResult<Vec<ActivityEntry>> {
    run(&st, move |s| s.board_activity(&slug, 100)).await
}

async fn create_item(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Body(mut i): Body<NewItem>,
) -> ApiResult<Item> {
    i.links = upgrade(i.links).await;
    run(&st, move |s| s.create_item(&slug, i)).await
}

async fn get_item(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Item> {
    let id = parse_id(&id)?;
    run(&st, move |s| s.item(id)).await
}

async fn patch_item(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Body(p): Body<ItemPatch>,
) -> ApiResult<Item> {
    let id = parse_id(&id)?;
    run(&st, move |s| s.patch_item(id, p)).await
}

async fn item_history(
    State(st): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Vec<HistoryEntry>> {
    let id = parse_id(&id)?;
    run(&st, move |s| s.item_history(id)).await
}

async fn add_link(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Body(l): Body<NewLink>,
) -> ApiResult<Link> {
    let id = parse_id(&id)?;
    let url = upgrade(vec![l.url]).await.remove(0);
    run(&st, move |s| s.add_link(id, &url, l.label)).await
}

async fn patch_link(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Body(p): Body<LinkPatch>,
) -> ApiResult<Link> {
    let id = parse_id(&id)?;
    run(&st, move |s| s.patch_link(id, p)).await
}

async fn remove_link(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Link> {
    let id = parse_id(&id)?;
    run(&st, move |s| s.remove_link(id)).await
}

async fn parse_link(Query(q): Query<HashMap<String, String>>) -> ApiResult<ParsedLink> {
    let url = q
        .get("url")
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "missing ?url=".into()))?;
    let url = upgrade(vec![url.clone()]).await.remove(0);
    Ok(Json(store::parse_link(&url)?))
}

/// Canonicalize pasted links (network lookups) before taking the store lock.
async fn upgrade(urls: Vec<String>) -> Vec<String> {
    let fallback = urls.clone();
    tokio::task::spawn_blocking(move || urls.iter().map(|u| crate::resolve::upgrade(u)).collect())
        .await
        .unwrap_or(fallback)
}

async fn events(State(st): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = WatchStream::from_changes(st.changes).map(|id| {
        Ok(Event::default()
            .event("change")
            .data(json!({ "txn_id": id }).to_string()))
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
    match Assets::get("index.html") {
        Some(index) => (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            index.data,
        )
            .into_response(),
        None => (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            NOT_BUILT,
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body as HttpBody;
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    fn test_app() -> Router {
        let store = Store::open_in_memory("web").unwrap();
        let (_tx, rx) = watch::channel(0);
        app(Arc::new(Mutex::new(store)), rx)
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1:7777");
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(HttpBody::from(b.to_string())),
            None => req.body(HttpBody::empty()),
        }
        .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, v)
    }

    #[tokio::test]
    async fn api_smoke() {
        let app = test_app();
        let (st, b) = call(
            &app,
            "POST",
            "/api/boards",
            Some(json!({"slug": "ops", "name": "Ops", "columns": [
                {"key": "todo", "name": "To do"}, {"key": "done", "name": "Done", "wip_limit": 3}
            ]})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["columns"][1]["wip_limit"], 3);

        let (st, item) = call(
            &app,
            "POST",
            "/api/boards/ops/items",
            Some(
                json!({"title": "Fix it", "links": ["https://globex.atlassian.net/browse/NEG-9"]}),
            ),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{item}");
        assert_eq!(item["status"], "todo");
        assert_eq!(item["links"][0]["kind"], "jira");
        assert_eq!(item["links"][0]["ref"]["key"], "NEG-9");
        let id = item["id"].as_i64().unwrap();

        let (st, item) = call(
            &app,
            "PATCH",
            &format!("/api/items/{id}"),
            Some(json!({"base_rev": 1, "note": "waiting", "move": {"status": "done", "before_id": null}})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{item}");
        assert_eq!(
            (item["rev"].as_i64(), item["status"].as_str()),
            (Some(2), Some("done"))
        );

        let (st, err) = call(
            &app,
            "PATCH",
            &format!("/api/items/{id}"),
            Some(json!({"base_rev": 1, "note": "stale"})),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert!(err["error"].is_string());

        let (st, link) = call(
            &app,
            "POST",
            &format!("/api/items/{id}/links"),
            Some(json!({"url": "https://globex.slack.com/archives/C1/p1712345678123456"})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{link}");
        let (st, _) = call(&app, "DELETE", &format!("/api/links/{}", link["id"]), None).await;
        assert_eq!(st, StatusCode::OK);

        let (_, hist) = call(&app, "GET", &format!("/api/items/{id}/history"), None).await;
        let kinds: Vec<&str> = hist
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["item", "link", "item", "link", "link"]);
        assert_eq!(hist[4]["action"], "removed");

        let (_, board) = call(&app, "GET", "/api/boards/ops", None).await;
        assert_eq!(board["board"]["slug"], "ops");
        assert_eq!(board["items"].as_array().unwrap().len(), 1);

        let (_, act) = call(&app, "GET", "/api/boards/ops/activity", None).await;
        assert_eq!(act[0]["item_title"], "Fix it");
        assert_eq!(act[0]["type"], "link");

        let (st, parsed) = call(&app, "GET", "/api/parse-link?url=o%2Fr%2342", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(parsed["kind"], "github_pr");

        let (st, err) = call(&app, "POST", "/api/boards", Some(json!({"nope": 1}))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert!(err["error"].is_string());
        let (st, _) = call(&app, "GET", "/api/items/999", None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, _) = call(&app, "GET", "/api/nope", None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        let req = Request::builder()
            .uri("/api/boards")
            .header(header::HOST, "evil.example:7777")
            .body(HttpBody::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
}
