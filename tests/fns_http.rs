use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use belladonna::Result;
use belladonna::application::{Application, FnsAuthenticator, FnsHttpReader, FnsSession};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

mod common;
use common::MemorySecrets;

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
    list_error: Option<StatusCode>,
    fail_second_page: bool,
    auth_status: AuthStatus,
    refreshes: usize,
    malformed_detail: bool,
    offsets: Vec<u64>,
    date_filters: Vec<Value>,
    old_page_offset: Option<u64>,
    details: Vec<String>,
}

#[derive(Default, PartialEq, Eq)]
enum AuthStatus {
    #[default]
    Valid,
    RefreshUnavailable,
    NeedsRefresh,
    RefreshRejected,
}

async fn receipts(
    State(fixture): State<Arc<Mutex<Fixture>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut fixture = fixture.lock().unwrap();
    let token = &headers["authorization"];
    let rejected = match fixture.auth_status {
        AuthStatus::Valid => false,
        AuthStatus::RefreshUnavailable | AuthStatus::NeedsRefresh => {
            token == "Bearer fixture-authorization"
        }
        AuthStatus::RefreshRejected => token != "Bearer signed-in-again",
    };
    if rejected {
        return (StatusCode::UNAUTHORIZED, Json(Value::Null));
    }
    let offset = body["offset"].as_u64().unwrap();
    assert!(body["dateTo"].is_null());
    fixture.offsets.push(offset);
    fixture.date_filters.push(body["dateFrom"].clone());
    if let Some(status) = fixture.list_error {
        return (
            status,
            Json(json!({"message": "invalid receipt filter", "echo": token.to_str().unwrap()})),
        );
    }
    if fixture.fail_second_page && offset > 0 {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
    }
    let list: &[&str] = if fixture.second_pass {
        &["c", "17", "b"]
    } else {
        &["17", "b"]
    };
    let index = usize::try_from(offset).unwrap();
    let old_page = fixture.old_page_offset.is_some_and(|start| offset >= start);
    let key = if old_page && offset == 1 && !body["dateFrom"].is_null() {
        "old-uncached"
    } else {
        list[index]
    };
    let key = if key == "17" && !fixture.second_pass {
        json!(17)
    } else {
        json!(key)
    };
    let created_date = if old_page {
        "2000-01-01T12:00:00".to_owned()
    } else if let Some(cutoff) = body["dateFrom"]
        .as_str()
        .filter(|_| fixture.old_page_offset.is_some())
    {
        format!("{cutoff}T00:00:00")
    } else {
        format!("{}T12:00:00", chrono::Local::now().date_naive())
    };
    (
        StatusCode::OK,
        Json(json!({
            "receipts": [{"key": key, "createdDate": created_date, "totalSum": "1.25"}],
            "hasMore": index + 1 < list.len(), "brands": [{"id": 12, "logo": "fixture-logo"}],
        })),
    )
}

#[tokio::test]
async fn later_runs_cover_the_gap_since_the_last_complete_scan_plus_one_month() {
    let fixture = Arc::new(Mutex::new(Fixture {
        second_pass: true,
        fail_second_page: true,
        old_page_offset: Some(1),
        ..Fixture::default()
    }));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()))
        .with_fns(
            Arc::new(Account),
            Arc::new(FnsHttpReader::new(&origin).unwrap()),
        );
    let id = app.add_live_fns("Тест", "9000000001").await.unwrap();
    app.set_selected_connections(std::slice::from_ref(&id))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "partial");
    fixture.lock().unwrap().fail_second_page = false;
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let previous_scan = chrono::DateTime::parse_from_rfc3339("2020-05-31T12:00:00Z").unwrap();
    let db = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(directory.path().join("belladonna.sqlite")),
    )
    .await
    .unwrap();
    assert_eq!(sqlx::query("UPDATE source_checkpoints SET cursor_json = json_object('scan_started_at', ?) WHERE connection_id = ?")
        .bind(previous_scan.timestamp_millis()).bind(&id).execute(&db).await.unwrap().rows_affected(), 1);
    {
        let mut fixture = fixture.lock().unwrap();
        assert_eq!(fixture.offsets, [0, 1, 0, 1, 2]);
        assert!(fixture.date_filters.iter().all(Value::is_null));
        assert_eq!(fixture.details, ["c", "17", "b"]);
        fixture.offsets.clear();
        fixture.date_filters.clear();
        fixture.details.clear();
    }

    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let history = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(history.expenses.len(), 3);
    let cutoff = previous_scan
        .with_timezone(&chrono::Local)
        .date_naive()
        .checked_sub_months(chrono::Months::new(1))
        .unwrap()
        .to_string();
    let records = app.get_fns_source_records(&id).await.unwrap();
    assert!(records.iter().any(|row| row.kind == "receipt_header"
        && row.key == "c"
        && row.payload_json.contains(&format!("{cutoff}T00:00:00"))));
    let fixture = fixture.lock().unwrap();
    assert_eq!(fixture.date_filters, [json!(cutoff), json!(cutoff)]);
    assert_eq!(fixture.offsets, [0, 1]);
    assert_eq!(fixture.details, Vec::<String>::new());
    server.abort();
}

async fn detail(
    State(fixture): State<Arc<Mutex<Fixture>>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut fixture = fixture.lock().unwrap();
    let key = body["key"].as_str().unwrap();
    fixture.details.push(key.to_owned());
    if fixture.malformed_detail && key == "17" {
        return (
            StatusCode::OK,
            Json(json!({"items": [{"name": "bad", "sum": {"amount": 125}}]})),
        );
    }
    if !fixture.second_pass && key == "b" {
        return (StatusCode::NOT_FOUND, Json(Value::Null));
    }
    (
        StatusCode::OK,
        Json(
            json!({"totalSum": 1.25, "operationType": "1", "items": [{"name": (key != "c").then_some(key), "sum": 1.25, "price": "1.25"}]}),
        ),
    )
}

async fn refresh(
    State(fixture): State<Arc<Mutex<Fixture>>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut fixture = fixture.lock().unwrap();
    fixture.refreshes += 1;
    assert_eq!(body["deviceInfo"]["sourceDeviceId"], "device-fixture");
    if fixture.auth_status == AuthStatus::RefreshRejected {
        assert_eq!(body["refreshToken"], "rotated-fixture");
        return (StatusCode::UNAUTHORIZED, Json(Value::Null));
    }
    assert_eq!(body["refreshToken"], "refresh-fixture");
    if fixture.auth_status == AuthStatus::RefreshUnavailable {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
    }
    let payload = URL_SAFE_NO_PAD.encode(br#"{"sub":{"id":"fixture-account"}}"#);
    (
        StatusCode::OK,
        Json(
            json!({"token": format!("header.{payload}.signature"), "refreshToken": "rotated-fixture"}),
        ),
    )
}

async fn start_fixture(fixture: Arc<Mutex<Fixture>>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let routes = Router::new()
        .route("/api/v1/receipt", post(receipts))
        .route("/api/v1/receipt/fiscal_data", post(detail))
        .route("/api/v1/auth/token", post(refresh))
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

#[derive(Default)]
struct RefreshableAccount(std::sync::atomic::AtomicUsize);

#[async_trait::async_trait]
impl FnsAuthenticator for RefreshableAccount {
    async fn sign_in(&self, _: &str, _: &CancellationToken) -> Result<FnsSession> {
        let token = if self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
            "fixture-authorization"
        } else {
            "signed-in-again"
        };
        Ok(
            FnsSession::new("fixture-account".into(), token.into()).with_device(
                Some("refresh-fixture".into()),
                json!({"sourceDeviceId": "device-fixture"}),
            ),
        )
    }
}

#[tokio::test]
async fn token_is_saved_without_http_and_list_rejection_has_redacted_diagnostics() {
    let fixture = Arc::new(Mutex::new(Fixture {
        list_error: Some(StatusCode::UNPROCESSABLE_ENTITY),
        ..Fixture::default()
    }));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let auth = Arc::new(RefreshableAccount::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()))
        .with_fns(auth.clone(), Arc::new(FnsHttpReader::new(&origin).unwrap()));
    let payload = URL_SAFE_NO_PAD.encode(br#"{"sub":{"id":"fixture-account"}}"#);
    let token = format!("fixture.{payload}.first");
    let saved = app
        .save_fns_token(None, "Тест", "9000000001", &token)
        .await
        .unwrap();
    assert_eq!(fixture.lock().unwrap().offsets, [] as [u64; 0]);
    let id = saved.connection_id;
    app.set_selected_connections(std::slice::from_ref(&id))
        .await
        .unwrap();

    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "failed");
    let error = run.connections[0].error.as_ref().unwrap();
    assert_eq!(error["code"], "provider_error");
    let diagnostic = &error["details"]["fns_details"][0];
    assert_eq!(diagnostic["endpoint"], "/api/v1/receipt");
    assert_eq!(diagnostic["method"], "POST");
    assert_eq!(diagnostic["status"], 422);
    assert_eq!(diagnostic["request"]["offset"], 0);
    assert!(
        diagnostic["response"]
            .as_str()
            .unwrap()
            .contains("invalid receipt filter")
    );
    assert!(!error.to_string().contains(&token));
    assert!(app.get_connection_settings(&id).await.unwrap().has_secret);

    fixture.lock().unwrap().list_error = None;
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(auth.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    server.abort();
}

#[tokio::test]
async fn manually_saved_token_is_used_without_interactive_sign_in() {
    let fixture = Arc::new(Mutex::new(Fixture::default()));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let auth = Arc::new(RefreshableAccount::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()))
        .with_fns(auth.clone(), Arc::new(FnsHttpReader::new(&origin).unwrap()));
    let payload = URL_SAFE_NO_PAD.encode(br#"{"sub":{"id":"fixture-account"}}"#);
    let initial_token = format!("fixture.{payload}.first");
    let saved = app
        .save_fns_token(
            None,
            "Тест",
            "9000000001",
            &format!("Bearer {initial_token}"),
        )
        .await
        .unwrap();
    let id = saved.connection_id.as_str();
    let settings = app.get_connection_settings(id).await.unwrap();
    assert!(settings.has_secret);
    assert!(
        !serde_json::to_string(&settings)
            .unwrap()
            .contains(&initial_token)
    );
    app.set_selected_connections(&[id.to_owned()])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    let other_payload = URL_SAFE_NO_PAD.encode(br#"{"sub":{"id":"different-account"}}"#);
    assert!(matches!(
        app.save_fns_token(
            Some((id, saved.config_revision)),
            "Другое",
            "9000000001",
            &format!("fixture.{other_payload}.third")
        )
        .await,
        Err(belladonna::Error::AccountMismatch)
    ));
    let replaced = app
        .save_fns_token(
            Some((id, saved.config_revision)),
            "Переименовано",
            "9000000001",
            &format!("fixture.{payload}.second"),
        )
        .await
        .unwrap();
    assert_eq!(replaced.config_revision, saved.config_revision + 1);
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    app.remove_connection(id).await.unwrap();
    let restored = app
        .save_fns_token(None, "Повторно", "9000000001", &initial_token)
        .await
        .unwrap();
    app.set_selected_connections(&[restored.connection_id])
        .await
        .unwrap();
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "succeeded");
    assert_eq!(run.connections[0].connection_id, id);
    assert!(app.get_connection_settings(id).await.unwrap().has_secret);
    assert_eq!(auth.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    server.abort();
}

#[tokio::test]
async fn fns_reuses_and_refreshes_the_saved_session_after_reopening_the_application() {
    let fixture = Arc::new(Mutex::new(Fixture::default()));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let auth = Arc::new(RefreshableAccount::default());
    for attempt in 0..6 {
        {
            let mut fixture = fixture.lock().unwrap();
            fixture.auth_status = match attempt {
                0 => AuthStatus::Valid,
                1 => AuthStatus::RefreshUnavailable,
                2 | 3 => AuthStatus::NeedsRefresh,
                _ => AuthStatus::RefreshRejected,
            };
        }
        let app = Application::open(directory.path(), attempt == 0)
            .await
            .unwrap()
            .with_secret_store(secrets.clone())
            .with_fns(auth.clone(), Arc::new(FnsHttpReader::new(&origin).unwrap()));
        if attempt == 0 {
            let id = app.add_live_fns("Тест", "9000000001").await.unwrap();
            app.set_selected_connections(&[id]).await.unwrap();
        }
        let expected = if attempt == 1 { "failed" } else { "succeeded" };
        assert_eq!(app.sync_run().await.unwrap().state, expected);
        assert_eq!(
            auth.0.load(std::sync::atomic::Ordering::Relaxed),
            if attempt < 4 { 1 } else { 2 }
        );
    }
    assert_eq!(fixture.lock().unwrap().refreshes, 3);
    server.abort();
}

#[tokio::test]
async fn a_malformed_detail_does_not_block_other_receipts_and_is_retried() {
    let fixture = Arc::new(Mutex::new(Fixture {
        second_pass: true,
        malformed_detail: true,
        ..Fixture::default()
    }));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()))
        .with_fns(
            Arc::new(Account),
            Arc::new(FnsHttpReader::new(&origin).unwrap()),
        );
    let id = app.add_live_fns("Тест", "9000000001").await.unwrap();
    app.set_selected_connections(&[id]).await.unwrap();
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "partial");
    assert_eq!(
        run.connections[0].error.as_ref().unwrap()["code"],
        "invalid_json"
    );
    let diagnostic = &run.connections[0].error.as_ref().unwrap()["details"]["fns_details"][0];
    assert_eq!(diagnostic["request"], json!({"key": "17"}));
    assert_eq!(diagnostic["status"], 200);
    assert!(
        diagnostic["reason"]
            .as_str()
            .unwrap()
            .contains("items[0].sum")
    );
    let response: Value = serde_json::from_str(diagnostic["response"].as_str().unwrap()).unwrap();
    assert_eq!(response["items"][0]["sum"], json!({"amount": 125}));
    let report = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(report.expenses.len(), 2);
    assert_eq!(report.unallocated_receipts.len(), 1);
    {
        let mut fixture = fixture.lock().unwrap();
        fixture.malformed_detail = false;
        fixture.details.clear();
    }
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(fixture.lock().unwrap().details, ["17"]);
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        375
    );
    server.abort();
}

#[tokio::test]
async fn each_run_reads_the_first_page_and_fetches_only_missing_receipt_details() {
    let fixture = Arc::new(Mutex::new(Fixture::default()));
    let (origin, server) = start_fixture(fixture.clone()).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()))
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
    let report = app.get_expense_report(None, None).await.unwrap();
    assert!(
        report
            .expenses
            .iter()
            .any(|row| row.title == "Позиция без названия" && row.amount_cents == 125)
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
        .with_secret_store(Arc::new(MemorySecrets::default()))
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
        .with_secret_store(Arc::new(MemorySecrets::default()))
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
