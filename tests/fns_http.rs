use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use belladona::Result;
use belladona::application::{Application, FnsAuthenticator, FnsHttpReader, FnsSession};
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
    offsets: Vec<u64>,
    details: Vec<String>,
}

async fn receipts(
    State(fixture): State<Arc<Mutex<Fixture>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let mut fixture = fixture.lock().unwrap();
    let offset = body["offset"].as_u64().unwrap();
    assert!(body["dateFrom"].is_null() && body["dateTo"].is_null());
    fixture.offsets.push(offset);
    let list: &[&str] = if fixture.second_pass {
        &["c", "a", "b"]
    } else {
        &["a", "b"]
    };
    let index = usize::try_from(offset).unwrap();
    let key = list[index];
    Json(json!({
        "receipts": [{"key": key, "createdDate": "2026-11-28T15:22:30", "totalSum": "1.25"}],
        "hasMore": index + 1 < list.len(), "brands": [],
    }))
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

#[tokio::test]
async fn each_run_reads_the_first_page_and_fetches_only_missing_receipt_details() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let fixture = Arc::new(Mutex::new(Fixture::default()));
    let routes = Router::new()
        .route("/api/v1/receipt", post(receipts))
        .route("/api/v1/receipt/fiscal_data", post(detail))
        .with_state(fixture.clone());
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });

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
        assert_eq!(fixture.details, ["a", "b"]);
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
