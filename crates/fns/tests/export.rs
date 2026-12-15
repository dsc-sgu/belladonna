use axum::{Json, Router, http::StatusCode, routing::post};
use fns::{Client, Session};
use serde_json::{Value, json};

async fn serve(app: Router) -> Client {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Client::new(&origin).unwrap()
}

#[tokio::test]
async fn download_keeps_only_unique_available_documents_since_cutoff() {
    let app = Router::new()
        .route(
            "/api/v1/receipt",
            post(|Json(body): Json<Value>| async move {
                assert_eq!(body["dateFrom"], "2026-03-01");
                let header = json!({"key":17,"createdDate":"2026-03-01T00:00:00"});
                match body["offset"].as_u64().unwrap() {
                    0 => Json(json!({"receipts":[header],"hasMore":true})),
                    1 => Json(json!({"receipts":[header,
                    {"key":"missing","createdDate":"2026-03-01T00:00:00"},
                    {"key":"old","createdDate":"2026-02-28T23:59:59"}
                ],"hasMore":true})),
                    _ => panic!("unexpected page"),
                }
            }),
        )
        .route(
            "/api/v1/receipt/fiscal_data",
            post(|Json(body): Json<Value>| async move {
                match body["key"].as_str().unwrap() {
                    "17" => (
                        StatusCode::OK,
                        Json(json!({"fiscalDriveNumber":"001","fiscalDocumentNumber":5,
                    "fiscalSign":"0009","dateTime":"2026-03-01T00:00:00","operationType":1,
                    "totalSum":100,"items":[{"sum":100,"quantity":1,"price":100}],"extra":true})),
                    ),
                    "missing" => (StatusCode::NOT_FOUND, Json(Value::Null)),
                    _ => panic!("unexpected detail"),
                }
            }),
        );
    let client = serve(app).await;
    let mut session = Session::new("fixture".into(), "private".into());
    let result = client
        .download(&mut session, Some("2026-03-01".parse().unwrap()))
        .await
        .unwrap();
    assert_eq!((result.documents.len(), result.unavailable), (1, 1));
    let data = serde_json::to_string(&result.documents).unwrap();
    assert!(data.contains("extra"));
    assert!(!data.contains("private"));
    assert_eq!(fns::parse(&data).unwrap()[0].id(), "001:5:0009");
}

#[tokio::test]
async fn broken_pagination_does_not_loop_forever() {
    let client = serve(Router::new().route(
        "/api/v1/receipt",
        post(|| async { Json(json!({"receipts":[],"hasMore":true})) }),
    ))
    .await;
    let mut session = Session::new("fixture".into(), "private".into());
    assert!(matches!(
        client.download(&mut session, None).await,
        Err(fns::Error::Invalid(_))
    ));
}
