use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use belladonna::Result;
use belladonna::application::{Application, FnsAuthenticator, FnsHttpReader, FnsSession};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

struct Account;

#[async_trait::async_trait]
impl FnsAuthenticator for Account {
    async fn sign_in(&self, _: &str, _: &CancellationToken) -> Result<FnsSession> {
        Ok(FnsSession::new(
            "fixture-account".into(),
            "fixture-authorization".into(),
        ))
    }
}

#[derive(Default)]
struct Fixture {
    second_pass: bool,
    fail_second_page: bool,
    offsets: Vec<u64>,
    details: Vec<String>,
}

async fn receipts(
    State(fixture): State<Arc<Mutex<Fixture>>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut fixture = fixture.lock().unwrap();
    let offset = body["offset"].as_u64().unwrap();
    assert!(body["dateFrom"].is_null() && body["dateTo"].is_null());
    fixture.offsets.push(offset);
    if fixture.fail_second_page && offset > 0 {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
    }
    let list: &[&str] = if fixture.second_pass {
        &["c", "17", "b"]
    } else {
        &["17", "b"]
    };
    let index = usize::try_from(offset).unwrap();
    let key = list[index];
    let key = if key == "17" && !fixture.second_pass {
        json!(17)
    } else {
        json!(key)
    };
    (
        StatusCode::OK,
        Json(json!({
            "receipts": [{"key": key, "createdDate": "2026-11-28T15:22:30", "totalSum": "1.25"}],
            "hasMore": index + 1 < list.len(), "brands": [{"id": 12, "logo": "fixture-logo"}],
        })),
    )
}

async fn detail(
    State(fixture): State<Arc<Mutex<Fixture>>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut fixture = fixture.lock().unwrap();
    let key = body["key"].as_str().unwrap();
    fixture.details.push(key.to_owned());
    if !fixture.second_pass && key == "b" {
        return (StatusCode::NOT_FOUND, Json(Value::Null));
    }
    (
        StatusCode::OK,
        Json(json!({"totalSum": 125, "operationType": 1, "items": [{"name": key, "sum": 125}]})),
    )
}

async fn start_fixture(fixture: Arc<Mutex<Fixture>>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let routes = Router::new()
        .route("/api/v1/receipt", post(receipts))
        .route("/api/v1/receipt/fiscal_data", post(detail))
        .route(
            "/api/v1/user/profile",
            get(|| async { Json(json!({"name":"fixture"})) }),
        )
        .route(
            "/api/v1/identifiers",
            get(|| async { Json(json!({"ids":["fixture-id"]})) }),
        )
        .route(
            "/api/v1/notification/count",
            get(|| async { Json(json!({"count":1})) }),
        )
        .route(
            "/api/v1/notification/list",
            get(|| async {
                Json(json!({
                    "content": [{"id":5,"title":"fixture notification"}], "hasMore":false
                }))
            }),
        )
        .route(
            "/api/v1/partner",
            get(|| async { Json(json!({"partners":[{"partnerCode":"fixture"}]})) }),
        )
        .route(
            "/api/v1/partner/fixture/image",
            get(|| async { ([("content-type", "image/png")], vec![1u8, 2, 3]) }),
        )
        .route(
            "/api/v1/partner/fixture/image/full",
            get(|| async { StatusCode::NOT_FOUND }),
        )
        .with_state(fixture);
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    (origin, server)
}

#[tokio::test]
async fn each_run_reads_the_first_page_and_fetches_only_missing_receipt_details() {
    let fixture = Arc::new(Mutex::new(Fixture::default()));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_fns(
            Arc::new(Account),
            Arc::new(FnsHttpReader::new(&origin).unwrap()),
        );
    let id = app.add_live_fns("Тест", "9000000001").await.unwrap();
    app.set_selected_connections(&[id]).await.unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        125
    );
    {
        let mut fixture = fixture.lock().unwrap();
        assert_eq!(fixture.offsets, [0, 1]);
        assert_eq!(fixture.details, ["17", "b"]);
        fixture.second_pass = true;
        fixture.offsets.clear();
        fixture.details.clear();
    }

    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        375
    );
    let fixture = fixture.lock().unwrap();
    assert_eq!(fixture.offsets, [0, 1, 2]);
    assert_eq!(fixture.details, ["c", "b"]);
    server.abort();
}

#[tokio::test]
async fn a_partial_read_keeps_unseen_receipts_and_exposes_the_archived_provider_data() {
    let fixture = Arc::new(Mutex::new(Fixture {
        second_pass: true,
        ..Fixture::default()
    }));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_fns(
            Arc::new(Account),
            Arc::new(FnsHttpReader::new(&origin).unwrap()),
        );
    let id = app.add_live_fns("Тест", "9000000001").await.unwrap();
    app.set_selected_connections(std::slice::from_ref(&id))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    let archive = app.get_fns_source_records(&id).await.unwrap();
    for (kind, key) in [
        ("brands", "12"),
        ("account", "profile"),
        ("account", "identifiers"),
        ("account", "notificationCount"),
        ("account", "partners"),
        ("notifications", "5"),
        ("partnerImages", "fixture/image"),
        ("receiptPageMetadata", "0"),
    ] {
        assert!(
            archive.iter().any(|row| row.kind == kind && row.key == key),
            "{kind} {key}"
        );
    }
    fixture.lock().unwrap().fail_second_page = true;
    assert_eq!(app.sync_run().await.unwrap().state, "partial");
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .expenses
            .len(),
        3
    );
    server.abort();
}

#[tokio::test]
async fn reconnecting_a_confirmed_fns_account_reuses_its_history_and_cached_details() {
    let fixture = Arc::new(Mutex::new(Fixture::default()));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_fns(
            Arc::new(Account),
            Arc::new(FnsHttpReader::new(&origin).unwrap()),
        );
    let initial = app
        .add_live_fns("Первое подключение", "9000000001")
        .await
        .unwrap();
    app.set_selected_connections(std::slice::from_ref(&initial))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let history = app.get_expense_report(None, None).await.unwrap();
    app.remove_connection(&initial).await.unwrap();

    let replacement = app
        .add_live_fns("Повторное подключение", "9000000001")
        .await
        .unwrap();
    assert_ne!(replacement, initial);
    app.set_selected_connections(&[replacement]).await.unwrap();
    fixture.lock().unwrap().details.clear();
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "succeeded");
    assert_eq!(run.connections[0].connection_id, initial);
    let list = app.list_connections().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].connection_id, initial);
    assert!(list[0].selected);
    assert_eq!(
        app.get_expense_report(None, None).await.unwrap().expenses[0].id,
        history.expenses[0].id
    );
    assert_eq!(fixture.lock().unwrap().details, ["b"]);
    server.abort();
}
