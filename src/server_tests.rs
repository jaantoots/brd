use super::*;
use axum::body::Body as HttpBody;
use http_body_util::BodyExt;
use tower::ServiceExt;

fn test_app() -> (Router, Arc<Mutex<Store>>) {
    let mut store = Store::open_in_memory("web").unwrap();
    store
        .create_board(NewBoard {
            slug: "ops".into(),
            name: Some("Ops".into()),
        })
        .unwrap();
    let store = Arc::new(Mutex::new(store));
    let (_tx, rx) = watch::channel(0);
    (app(AppState::new(store.clone(), rx)), store)
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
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
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_local_item_from_new_to_closed() {
    let (app, store) = test_app();
    let post = async |uri: String, body: Value| {
        let (st, v) = call(&app, "POST", &uri, Some(body)).await;
        assert_eq!(st, StatusCode::OK, "{uri}: {v}");
        v
    };
    let item = post(
        "/api/boards/ops/items".into(),
        json!({"title": "Fix it", "links": ["https://acme.atlassian.net/browse/NEG-9"]}),
    )
    .await;
    assert_eq!(item["status"], "open");
    let at = format!("/api/items/{}", item["id"]);
    post(
        format!("{at}/seen"),
        json!({"text": "again", "where": "eu"}),
    )
    .await;
    let ask = {
        let mut s = store.lock().unwrap();
        let id = item["id"].as_i64().unwrap();
        let new = NewAsk {
            question: "Which?".into(),
            options: vec!["a".into(), "b".into()],
            default: None,
        };
        s.claim(id, "one", "w", false).unwrap();
        s.ask(id, "one", new).unwrap()
    };
    let a = post(
        format!("/api/asks/{}/answer", ask.id),
        json!({"answer": "2"}),
    )
    .await;
    assert_eq!(a["answer"], "b");
    {
        let mut s = store.lock().unwrap();
        let ids: Vec<i64> = (s.untold(Some("one")).unwrap().iter())
            .map(|(_, e)| e.id)
            .collect();
        assert_eq!(ids.len(), 1);
        s.told(&ids, "one").unwrap();
    }

    let patch = async |body: Value| call(&app, "PATCH", &at, Some(body)).await;
    let (st, held) = patch(json!({"waiting": {"on": "Ana"}})).await;
    assert_eq!(
        (st, &held["facts"][0]["is"]),
        (StatusCode::OK, &json!("waiting"))
    );
    let (_, free) = patch(json!({"waiting": null})).await;
    assert_eq!(free["facts"], json!([]));
    let (st, _) = patch(json!({"base_rev": 1, "title": "stale"})).await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = patch(json!({"status": "done"})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (_, closed) = patch(json!({"closed": {"outcome": "recorded"}})).await;
    assert_eq!(closed["status"], "closed");

    let (_, v) = call(&app, "GET", "/api/boards/ops", None).await;
    assert_eq!(v["rows"], json!([]));
    let (_, v) = call(&app, "GET", "/api/boards/ops?all=1", None).await;
    assert_eq!(v["rows"].as_array().unwrap().len(), 1);
    let (_, d) = call(&app, "GET", &at, None).await;
    assert!(d["activity"].as_array().unwrap().len() >= 6);
}

#[tokio::test]
async fn acknowledging_can_be_undone() {
    let (app, store) = test_app();
    let id = {
        let mut s = store.lock().unwrap();
        let new = NewItem {
            title: "x".into(),
            ..Default::default()
        };
        let id = s.create_item("ops", new).unwrap().id;
        s.actor = "claude".into();
        s.add_occurrence(id, Occurrence::default()).unwrap();
        s.actor = "web".into();
        id
    };
    let at = format!("/api/items/{id}");
    let (_, v) = call(&app, "POST", &format!("{at}/ack"), Some(json!({}))).await;
    assert_eq!(v["prior"], Value::Null);
    assert!(!store.lock().unwrap().row(id).unwrap().unread);
    call(
        &app,
        "POST",
        &format!("{at}/unack"),
        Some(json!({"at": v["prior"]})),
    )
    .await;
    assert!(store.lock().unwrap().row(id).unwrap().unread);
}

#[tokio::test]
async fn unknown_and_foreign_requests_are_refused() {
    let (app, _) = test_app();
    for (method, uri, body, want) in [
        ("GET", "/api/items/999", None, StatusCode::NOT_FOUND),
        ("GET", "/api/nope", None, StatusCode::NOT_FOUND),
        (
            "POST",
            "/api/items/1/explode",
            Some(json!({})),
            StatusCode::NOT_FOUND,
        ),
        (
            "POST",
            "/api/boards/ops/items",
            Some(json!({"nope": 1})),
            StatusCode::BAD_REQUEST,
        ),
        // Sources can hold a command, so there is no way to set them here.
        (
            "PATCH",
            "/api/boards/ops",
            Some(json!({"sources": {}})),
            StatusCode::METHOD_NOT_ALLOWED,
        ),
    ] {
        let (st, _) = call(&app, method, uri, body).await;
        assert_eq!(st, want, "{method} {uri}");
    }
    for (host, origin, want) in [
        ("evil.example:7777", None, StatusCode::FORBIDDEN),
        (
            "127.0.0.1:7777",
            Some("https://evil.example"),
            StatusCode::FORBIDDEN,
        ),
        (
            "127.0.0.1:7777",
            Some("http://127.0.0.1:3000"),
            StatusCode::FORBIDDEN,
        ),
        ("127.0.0.1:7777", Some("null"), StatusCode::FORBIDDEN),
        (
            "127.0.0.1:7777",
            Some("http://127.0.0.1:7777"),
            StatusCode::OK,
        ),
        ("localhost:7777", None, StatusCode::OK),
    ] {
        let mut req = Request::builder()
            .uri("/api/boards")
            .header(header::HOST, host);
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        let res = app
            .clone()
            .oneshot(req.body(HttpBody::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), want, "{host} {origin:?}");
    }
    for (from, uri, want) in [
        ("cross-site", "/api/boards", StatusCode::FORBIDDEN),
        ("same-site", "/api/boards", StatusCode::FORBIDDEN),
        ("same-origin", "/api/boards", StatusCode::OK),
        // Following a link to the page is fine.
        ("cross-site", "/b/ops", StatusCode::OK),
    ] {
        let req = Request::builder()
            .uri(uri)
            .header(header::HOST, "127.0.0.1:7777")
            .header("sec-fetch-site", from)
            .body(HttpBody::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            want,
            "{from} {uri}"
        );
    }
}
