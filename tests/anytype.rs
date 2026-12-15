#![cfg(feature = "anytype")]

use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::get,
};
use belladonna::Result;
use belladonna::application::{AnytypeCredential, AnytypeDraft, Application, SecretStore};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct MemorySecrets(Mutex<BTreeMap<String, String>>);

#[async_trait::async_trait]
impl SecretStore for MemorySecrets {
    async fn put(&self, value: &str) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.0.lock().unwrap().insert(id.clone(), value.to_owned());
        Ok(id)
    }

    async fn get(&self, id: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or(belladonna::Error::SecretUnavailable)
    }

    async fn remove(&self, id: &str) -> Result<()> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

async fn spaces(headers: HeaderMap) -> (StatusCode, Json<Value>) {
    if !matches!(
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer fixture-token" | "Bearer second-token")
    ) {
        return (StatusCode::UNAUTHORIZED, Json(json!({})));
    }
    (
        StatusCode::OK,
        Json(json!({
            "data": [{"id":"s1", "name":"Тест"}, {"id":"s2","name":"Семейный"}], "has_more": false
        })),
    )
}

async fn serve(routes: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    (base, task)
}

fn draft(base: String) -> AnytypeDraft {
    AnytypeDraft {
        id: None,
        expected_revision: None,
        name: "Тест".to_owned(),
        base_url: base,
        space_id: "s1".to_owned(),
        read: true,
        write: true,
        mappings: Vec::new(),
    }
}

#[tokio::test]
async fn saving_anytype_keeps_the_token_in_the_secret_port() {
    let (base, server) = serve(Router::new().route("/v2/spaces", get(spaces))).await;
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(secrets.clone());
    let invalid = app
        .save_anytype(&draft(base.clone()), AnytypeCredential::Input("wrong"))
        .await;
    assert!(invalid.is_err());
    assert!(app.list_connections().await.unwrap().is_empty());

    let saved = app
        .save_anytype(
            &draft(base.clone()),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    drop(app);
    let restored = Application::open(directory.path(), false)
        .await
        .unwrap()
        .with_secret_store(secrets.clone());
    let settings = restored
        .get_connection_settings(&saved.connection_id)
        .await
        .unwrap();
    assert!(settings.has_secret);
    assert!(
        !serde_json::to_string(&settings)
            .unwrap()
            .contains("fixture-token")
    );
    let spaces = restored
        .inspect_anytype(&base, AnytypeCredential::Saved(&saved.connection_id))
        .await
        .unwrap();
    assert_eq!(spaces[0].name, "Тест");
    assert_eq!(secrets.0.lock().unwrap().len(), 1);
    server.abort();
}

#[tokio::test]
async fn stale_anytype_settings_discard_the_prepared_secret() {
    let (base, server) = serve(Router::new().route("/v2/spaces", get(spaces))).await;
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(secrets.clone());
    let mut draft = draft(base);
    let initial = app
        .save_anytype(&draft, AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    let id = initial.connection_id;
    draft.id = Some(id.clone());
    draft.expected_revision = Some(initial.config_revision);
    app.rename_connection(&id, "Новая версия", initial.config_revision)
        .await
        .unwrap();

    let result = app
        .save_anytype(&draft, AnytypeCredential::Input("second-token"))
        .await;
    assert!(result.is_err());
    let secrets = secrets.0.lock().unwrap();
    assert_eq!(secrets.values().collect::<Vec<_>>(), ["fixture-token"]);
    server.abort();
}

#[derive(Default)]
struct RemoteObjects {
    rows: Mutex<BTreeMap<String, Value>>,
    lose_next_create: std::sync::atomic::AtomicBool,
    hide_note_schema: std::sync::atomic::AtomicBool,
    deleted: Mutex<std::collections::BTreeSet<String>>,
}

async fn object_type() -> Json<Value> {
    Json(json!({
        "type_settings": {"property_definitions": [
            {"property":"total", "name":"Итог", "format":"number"},
            {"property":"parent", "name":"Чек", "format":"objects"},
            {"property":"amount", "name":"Сумма", "format":"number"},
            {"property":"day", "name":"Дата", "format":"date"},
            {"property":"from", "name":"Начало", "format":"date"},
            {"property":"to", "name":"Конец", "format":"date"},
            {"property":"note", "name":"Заметка", "format":"text"},
            {"property":"category_ref", "name":"Категория", "format":"objects"},
            {"property":"store_ref", "name":"Магазин", "format":"objects"},
            {"property":"party_ref", "name":"Контрагент", "format":"objects"},
            {"property":"address", "name":"Адрес", "format":"text"}
        ]}, "icon":{"format":"emoji", "emoji":"🧾"}
    }))
}

async fn create_object(
    axum::extract::State(remote): axum::extract::State<Arc<RemoteObjects>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut rows = remote.rows.lock().unwrap();
    let id = format!("object-{}", rows.len() + 1);
    rows.insert(id.clone(), body);
    if remote
        .lose_next_create
        .swap(false, std::sync::atomic::Ordering::SeqCst)
    {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
    }
    (StatusCode::CREATED, Json(json!({"id": id, "created":true})))
}

async fn patch_object(
    axum::extract::State(remote): axum::extract::State<Arc<RemoteObjects>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let mut rows = remote.rows.lock().unwrap();
    let object = rows.get_mut(&id).unwrap();
    if let Some(fields) = body["ops"][0]["set"].as_object() {
        for (key, value) in fields {
            object["properties"][key] = value.clone();
        }
    }
    Json(json!({"etag":"fixture"}))
}

fn field(local: &str, external: &str) -> belladonna::application::AnytypeFieldMapping {
    belladonna::application::AnytypeFieldMapping {
        local_field: local.to_owned(),
        external_field: external.to_owned(),
        direction: belladonna::application::FieldDirection::Export,
        conversion: None,
    }
}

fn mapped_export(base: String) -> AnytypeDraft {
    use belladonna::application::AnytypeMapping;

    let mut draft = draft(base);
    draft.read = false;
    draft.mappings = vec![
        AnytypeMapping {
            local_type: "receipt".into(),
            external_type: "invoice".into(),
            fields: vec![field("reported_total_cents", "total")],
        },
        AnytypeMapping {
            local_type: "expense".into(),
            external_type: "spending".into(),
            fields: vec![
                field("title", "name"),
                field("amount_cents", "amount"),
                field("receipt_id", "parent"),
            ],
        },
    ];
    draft
}

async fn import_test_receipt(app: &Application, data: &std::path::Path) -> String {
    let fns = app.add_archive("Архив", "fixture-fns").await.unwrap();
    let path = data.join("archive.json");
    std::fs::write(&path, json!({
        "version":1,
        "receipts": {"receipt-1":{"key":"receipt-1","createdDate":"2026-11-28T15:22:30","totalSum":"250.00"}},
        "fiscalData":{"receipt-1":{"totalSum":25000,"operationType":1,"items":[
            {"name":"Сыр","sum":19999},{"name":"Хлеб","sum":5001}
        ]}}
    }).to_string()).unwrap();
    app.import_archive(&fns, &path).await.unwrap();
    fns
}

#[tokio::test]
async fn publishing_a_receipt_links_both_expenses_to_the_confirmed_object() {
    use axum::routing::{patch, post};

    let remote = Arc::new(RemoteObjects::default());
    let routes = Router::new()
        .route("/v2/spaces", get(spaces))
        .route("/v2/spaces/s1/types/{key}", get(object_type))
        .route("/v2/spaces/s1/objects", post(create_object))
        .route("/v2/spaces/s1/objects/{id}", patch(patch_object))
        .with_state(remote.clone());
    let (base, server) = serve(routes).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    let fns = import_test_receipt(&app, directory.path()).await;
    let connection = app
        .save_anytype(
            &mapped_export(base),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    app.set_selected_connections(&[connection.connection_id])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    {
        let objects = remote.rows.lock().unwrap();
        assert_eq!(objects.len(), 3);
        assert_eq!(objects["object-1"]["type"], "invoice");
        assert_eq!(objects["object-1"]["properties"]["total"], 25000);
        for id in ["object-2", "object-3"] {
            assert_eq!(objects[id]["properties"]["parent"], json!(["object-1"]));
        }
    }
    let path = directory.path().join("archive.json");
    let mut archive: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    archive["fiscalData"]["receipt-1"]["totalSum"] = json!(24999);
    std::fs::write(&path, archive.to_string()).unwrap();
    app.import_archive(&fns, &path).await.unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let objects = remote.rows.lock().unwrap();
    assert_eq!(objects.len(), 3);
    assert_eq!(objects["object-1"]["properties"]["total"], 24999);
    server.abort();
}

#[tokio::test]
async fn an_unconfirmed_create_is_not_replayed_when_anytype_cannot_identify_the_object() {
    let remote = Arc::new(RemoteObjects::default());
    remote
        .lose_next_create
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (base, server) = serve(
        Router::new()
            .route("/v2/spaces", get(spaces))
            .route("/v2/spaces/s1/types/{key}", get(object_type))
            .route("/v2/spaces/s1/objects", axum::routing::post(create_object))
            .with_state(remote.clone()),
    )
    .await;
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(secrets.clone());
    import_test_receipt(&app, directory.path()).await;
    let connection = app
        .save_anytype(
            &mapped_export(base),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    app.set_selected_connections(std::slice::from_ref(&connection.connection_id))
        .await
        .unwrap();
    let initial = app.sync_run().await.unwrap();
    assert_eq!(
        initial.connections[0].error.as_ref().unwrap()["code"],
        "delivery_unknown"
    );
    let details = app
        .anytype_delivery_details(&connection.connection_id)
        .await
        .unwrap();
    assert_eq!(details["receipt"]["total_cents"], 25000);
    assert_eq!(details["diagnostic"]["method"], "POST");
    assert_eq!(details["diagnostic"]["status"], 503);
    assert_eq!(details["diagnostic"]["request"]["type"], "invoice");
    assert_eq!(details["diagnostic"]["response"], "null");
    drop(app);
    let restored = Application::open(directory.path(), false)
        .await
        .unwrap()
        .with_secret_store(secrets);
    let repeated = restored.sync_run().await.unwrap();
    assert_eq!(
        repeated.connections[0].error.as_ref().unwrap()["code"],
        "delivery_unknown"
    );
    assert_eq!(remote.rows.lock().unwrap().len(), 1);
    assert_eq!(
        restored
            .anytype_delivery_details(&connection.connection_id)
            .await
            .unwrap(),
        details
    );
    let key = details["operation_key"].as_str().unwrap();
    remote.rows.lock().unwrap().clear();
    remote
        .lose_next_create
        .store(true, std::sync::atomic::Ordering::SeqCst);
    restored.authorize_anytype_create_retry(key).await.unwrap();
    assert!(restored.authorize_anytype_create_retry(key).await.is_err());
    assert_eq!(restored.sync_run().await.unwrap().state, "failed");
    assert_eq!(restored.sync_run().await.unwrap().state, "failed");
    assert_eq!(remote.rows.lock().unwrap().len(), 1);
    remote.rows.lock().unwrap().clear();
    restored.authorize_anytype_create_retry(key).await.unwrap();
    assert_eq!(restored.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(remote.rows.lock().unwrap().len(), 3);
    server.abort();
}

async fn search_objects(
    axum::extract::State(remote): axum::extract::State<Arc<RemoteObjects>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let objects = remote.rows.lock().unwrap();
    let data: Vec<_> = objects.iter().filter(|(_, row)| row["type"] == body["type"])
        .map(|(id, row)| json!({
            "id":id, "name":row["name"], "type":row["type"], "properties":row["properties"], "space_id":"s1",
        })).collect();
    Json(json!({"data": data, "has_more": false}))
}

fn mapped_expenses(base: String) -> AnytypeDraft {
    use belladonna::application::{AnytypeMapping, FieldDirection};

    let mut draft = draft(base);
    let mut fields = vec![
        field("title", "name"),
        field("amount_cents", "amount"),
        field("expense_date", "day"),
        field("billing_from", "from"),
        field("billing_to", "to"),
        field("note", "note"),
    ];
    for field in &mut fields {
        field.direction = FieldDirection::Both;
    }
    draft.mappings = vec![AnytypeMapping {
        local_type: "expense".into(),
        external_type: "spending".into(),
        fields,
    }];
    draft
}

#[tokio::test]
async fn an_anytype_expense_without_a_receipt_reaches_the_local_report_and_json() {
    let remote = Arc::new(RemoteObjects::default());
    remote.rows.lock().unwrap().insert(
        "internet".into(),
        json!({
            "name":"Интернет", "type":"spending", "properties":{
                "amount":125_000, "day":"2026-11-28", "from":"2026-11-01", "to":"2026-11-30"
            }
        }),
    );
    let (base, server) = serve(
        Router::new()
            .route("/v2/spaces", get(spaces))
            .route("/v2/spaces/s1/types/{key}", get(object_type))
            .route("/v2/spaces/s1/search", axum::routing::post(search_objects))
            .route(
                "/v2/spaces/s1/objects/{id}",
                axum::routing::patch(patch_object),
            )
            .with_state(remote.clone()),
    )
    .await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    let output = directory.path().join("export.json");
    let json_connection = app.add_json("Выгрузка", &output).await.unwrap();
    let anytype = app
        .save_anytype(
            &mapped_expenses(base),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    app.set_selected_connections(&[json_connection, anytype.connection_id])
        .await
        .unwrap();

    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let report = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(report.total_cents, 125_000);
    assert_eq!(report.expenses[0].title, "Интернет");
    assert_eq!(report.expenses[0].receipt_id, None);
    let snapshot: Value = serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
    assert_eq!(snapshot["expenses"][0]["expense_date"], "2026-11-28");
    assert_eq!(snapshot["expenses"][0]["billing_from"], "2026-11-01");
    assert_eq!(snapshot["expenses"][0]["billing_to"], "2026-11-30");
    assert_eq!(remote.rows.lock().unwrap().len(), 1);
    server.abort();
}

#[tokio::test]
async fn reading_back_an_anytype_export_does_not_create_new_history_or_delivery() {
    let remote = Arc::new(RemoteObjects::default());
    let (base, server) = serve(
        Router::new()
            .route("/v2/spaces", get(spaces))
            .route("/v2/spaces/s1/types/{key}", get(object_type))
            .route("/v2/spaces/s1/search", axum::routing::post(search_objects))
            .route("/v2/spaces/s1/objects", axum::routing::post(create_object))
            .route(
                "/v2/spaces/s1/objects/{id}",
                axum::routing::patch(patch_object),
            )
            .with_state(remote.clone()),
    )
    .await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    import_test_receipt(&app, directory.path()).await;
    let output = directory.path().join("export.json");
    let json_connection = app.add_json("Выгрузка", &output).await.unwrap();
    let anytype = app
        .save_anytype(
            &mapped_expenses(base),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    app.set_selected_connections(&[json_connection, anytype.connection_id])
        .await
        .unwrap();

    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let first = std::fs::metadata(&output).unwrap().modified().unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        std::fs::metadata(&output).unwrap().modified().unwrap(),
        first
    );
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .expenses
            .len(),
        2
    );
    assert_eq!(remote.rows.lock().unwrap().len(), 2);
    server.abort();
}

async fn dynamic_type(
    axum::extract::State(remote): axum::extract::State<Arc<RemoteObjects>>,
) -> Json<Value> {
    let Json(mut document) = object_type().await;
    if remote
        .hide_note_schema
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        document["type_settings"]["property_definitions"]
            .as_array_mut()
            .unwrap()
            .retain(|field| field["property"] != "note");
    }
    Json(document)
}

#[rstest::rstest]
#[case::absent(None, false, Some("Обед"))]
#[case::explicit_clear(Some(Value::Null), false, None)]
#[case::removed_schema(Some(json!("Подменённая заметка")), true, Some("Обед"))]
#[tokio::test]
async fn a_partial_mapping_applies_only_explicit_allowed_fields(
    #[case] remote_note: Option<Value>,
    #[case] schema_changed: bool,
    #[case] visible_note: Option<&str>,
) {
    let remote = Arc::new(RemoteObjects::default());
    remote.rows.lock().unwrap().insert(
        "standalone".into(),
        json!({
            "name":"Обед", "type":"spending", "properties":{"amount":10000,"note":"Обед"}
        }),
    );
    let (base, server) = serve(
        Router::new()
            .route("/v2/spaces", get(spaces))
            .route("/v2/spaces/s1/types/{key}", get(dynamic_type))
            .route("/v2/spaces/s1/search", axum::routing::post(search_objects))
            .route(
                "/v2/spaces/s1/objects/{id}",
                axum::routing::patch(patch_object),
            )
            .with_state(remote.clone()),
    )
    .await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    let anytype = app
        .save_anytype(
            &mapped_expenses(base),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    app.set_selected_connections(&[anytype.connection_id])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    let mut properties = json!({"amount":12500});
    if let Some(note) = remote_note {
        properties["note"] = note;
    }
    remote.rows.lock().unwrap().get_mut("standalone").unwrap()["properties"] = properties;
    remote
        .hide_note_schema
        .store(schema_changed, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let report = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(report.total_cents, 12500);
    assert_eq!(report.expenses[0].note.as_deref(), visible_note);
    server.abort();
}

#[tokio::test]
async fn empty_anytype_rules_run_without_searching_or_writing_objects() {
    let (base, server) = serve(Router::new().route("/v2/spaces", get(spaces))).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    import_test_receipt(&app, directory.path()).await;
    let connection = app
        .save_anytype(&draft(base), AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    app.set_selected_connections(&[connection.connection_id])
        .await
        .unwrap();
    let status = app.sync_run().await.unwrap();
    assert_eq!(
        status.connections[0].read_status.as_deref(),
        Some("succeeded")
    );
    assert_eq!(
        status.connections[0].write_status.as_deref(),
        Some("succeeded")
    );
    server.abort();
}

#[tokio::test]
async fn reconnecting_the_same_space_preserves_the_published_objects() {
    use axum::routing::{patch, post};

    let remote = Arc::new(RemoteObjects::default());
    let routes = Router::new()
        .route("/v2/spaces", get(spaces))
        .route("/v2/spaces/s1/types/{key}", get(object_type))
        .route("/v2/spaces/s1/objects", post(create_object))
        .route("/v2/spaces/s1/objects/{id}", patch(patch_object))
        .with_state(remote.clone());
    let (base, server) = serve(routes).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    import_test_receipt(&app, directory.path()).await;
    let config = mapped_export(base);
    let initial = app
        .save_anytype(&config, AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    app.set_selected_connections(std::slice::from_ref(&initial.connection_id))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    app.remove_connection(&initial.connection_id).await.unwrap();
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .expenses
            .len(),
        2
    );
    assert_eq!(remote.rows.lock().unwrap().len(), 3);
    let restored = app
        .save_anytype(&config, AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    assert_eq!(restored.connection_id, initial.connection_id);
    app.set_selected_connections(&[restored.connection_id])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(remote.rows.lock().unwrap().len(), 3);
    server.abort();
}

#[tokio::test]
async fn adding_import_rules_revisits_previously_unmapped_objects_after_restart() {
    let remote = Arc::new(RemoteObjects::default());
    remote.rows.lock().unwrap().insert(
        "standalone".into(),
        json!({
            "name":"Ручная трата", "type":"spending", "properties":{"amount":3333}
        }),
    );
    let (base, server) = serve(
        Router::new()
            .route("/v2/spaces", get(spaces))
            .route("/v2/spaces/s1/types/{key}", get(object_type))
            .route("/v2/spaces/s1/search", axum::routing::post(search_objects))
            .route(
                "/v2/spaces/s1/objects/{id}",
                axum::routing::patch(patch_object),
            )
            .with_state(remote),
    )
    .await;
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(secrets.clone());
    let saved = app
        .save_anytype(
            &draft(base.clone()),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    let id = saved.connection_id;
    app.set_selected_connections(std::slice::from_ref(&id))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        0
    );

    let mut expanded = mapped_expenses(base);
    expanded.id = Some(id.clone());
    expanded.expected_revision = Some(saved.config_revision);
    app.save_anytype(&expanded, AnytypeCredential::Saved(&id))
        .await
        .unwrap();
    drop(app);
    let restored = Application::open(directory.path(), false)
        .await
        .unwrap()
        .with_secret_store(secrets);
    assert_eq!(restored.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        restored
            .get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        3333
    );
    server.abort();
}

async fn get_object(
    axum::extract::State(remote): axum::extract::State<Arc<RemoteObjects>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> (StatusCode, Json<Value>) {
    if remote.deleted.lock().unwrap().contains(&id) {
        return (StatusCode::GONE, Json(json!({"code":"object_deleted"})));
    }
    let rows = remote.rows.lock().unwrap();
    rows.get(&id).map_or_else(
        || (StatusCode::NOT_FOUND, Json(json!({"code":"not_found"}))),
        |row| (StatusCode::OK, Json(row.clone())),
    )
}

#[rstest::rstest]
#[case::confirmed_delete(true, 0)]
#[case::unconfirmed_absence(false, 3333)]
#[tokio::test]
async fn only_an_explicit_anytype_deletion_archives_a_standalone_expense(
    #[case] explicitly_deleted: bool,
    #[case] expected_total: i64,
) {
    use axum::routing::post;

    let remote = Arc::new(RemoteObjects::default());
    remote.rows.lock().unwrap().insert(
        "standalone".into(),
        json!({
            "name":"Трата", "type":"spending", "properties":{"amount":3333}
        }),
    );
    let (base, server) = serve(
        Router::new()
            .route("/v2/spaces", get(spaces))
            .route("/v2/spaces/s1/types/{key}", get(object_type))
            .route("/v2/spaces/s1/search", post(search_objects))
            .route(
                "/v2/spaces/s1/objects/{id}",
                get(get_object).patch(patch_object),
            )
            .with_state(remote.clone()),
    )
    .await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    let output = directory.path().join("export.json");
    let json_connection = app.add_json("Выгрузка", &output).await.unwrap();
    let anytype = app
        .save_anytype(
            &mapped_expenses(base),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    app.set_selected_connections(&[json_connection, anytype.connection_id])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        3333
    );

    remote.rows.lock().unwrap().remove("standalone");
    if explicitly_deleted {
        remote.deleted.lock().unwrap().insert("standalone".into());
    }
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        expected_total
    );
    let output: Value = serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
    assert_eq!(
        output["expenses"].as_array().unwrap().is_empty(),
        explicitly_deleted
    );
    server.abort();
}

fn edit_expenses_routes(remote: Arc<RemoteObjects>) -> Router {
    Router::new()
        .route("/v2/spaces", get(spaces))
        .route("/v2/spaces/s1/types/{key}", get(object_type))
        .route("/v2/spaces/s1/search", axum::routing::post(search_objects))
        .route("/v2/spaces/s1/objects", axum::routing::post(create_object))
        .route(
            "/v2/spaces/s1/objects/{id}",
            get(get_object).patch(patch_object),
        )
        .with_state(remote)
}

#[tokio::test]
async fn only_the_chosen_space_can_change_a_shared_field() {
    let source = Arc::new(RemoteObjects::default());
    source.rows.lock().unwrap().insert(
        "standalone".into(),
        json!({
            "name":"Трата", "type":"spending", "properties":{"amount":3333,"note":"Старая заметка"}
        }),
    );
    let copy = Arc::new(RemoteObjects::default());
    let (one, source_server) = serve(edit_expenses_routes(source.clone())).await;
    let (two, copy_server) = serve(edit_expenses_routes(copy.clone())).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    let left = app
        .save_anytype(
            &mapped_expenses(one),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    let right = app
        .save_anytype(
            &mapped_expenses(two),
            AnytypeCredential::Input("fixture-token"),
        )
        .await
        .unwrap();
    app.set_selected_connections(&[left.connection_id, right.connection_id.clone()])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let history = app.get_expense_report(None, None).await.unwrap();
    let entity = &history.expenses[0].id;

    source.rows.lock().unwrap().get_mut("standalone").unwrap()["properties"]["note"] =
        json!("Из первого");
    copy.rows.lock().unwrap().get_mut("object-1").unwrap()["properties"]["note"] =
        json!("Из второго");
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        app.get_expense_report(None, None).await.unwrap().expenses[0]
            .note
            .as_deref(),
        Some("Из первого")
    );

    app.assign_field_owner(entity, "note", &right.connection_id)
        .await
        .unwrap();
    source.rows.lock().unwrap().get_mut("standalone").unwrap()["properties"]["note"] =
        json!("Чужая правка");
    copy.rows.lock().unwrap().get_mut("object-1").unwrap()["properties"]["note"] =
        json!("Новый владелец");
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(
        app.get_expense_report(None, None).await.unwrap().expenses[0]
            .note
            .as_deref(),
        Some("Новый владелец")
    );
    source_server.abort();
    copy_server.abort();
}

#[tokio::test]
async fn confirming_a_match_counts_the_receipt_item_once() {
    let remote = Arc::new(RemoteObjects::default());
    remote.rows.lock().unwrap().insert(
        "manual".into(),
        json!({
            "name":"Сыр", "type":"spending", "properties":{
                "amount":19999, "day":"2026-11-28", "note":"Из ручной истории"
            }
        }),
    );
    let (base, server) = serve(edit_expenses_routes(remote)).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    import_test_receipt(&app, directory.path()).await;
    let mut config = mapped_expenses(base);
    config.write = false;
    for mapping in &mut config.mappings {
        for field in &mut mapping.fields {
            field.direction = belladonna::application::FieldDirection::Import;
        }
    }
    let connection = app
        .save_anytype(&config, AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    app.set_selected_connections(&[connection.connection_id])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let before = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(before.total_cents, 44999);
    let manual = before
        .expenses
        .iter()
        .find(|row| row.receipt_id.is_none())
        .unwrap();
    let candidates = app.find_expense_matches(&manual.id).await.unwrap();
    assert_eq!(candidates.len(), 1);
    app.confirm_expense_match(&manual.id, &candidates[0].id)
        .await
        .unwrap();
    let after = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(after.total_cents, 25000);
    assert_eq!(
        after
            .expenses
            .iter()
            .find(|row| row.id == candidates[0].id)
            .unwrap()
            .note
            .as_deref(),
        Some("Из ручной истории")
    );
    server.abort();
}

#[tokio::test]
async fn imported_expenses_resolve_categories_shops_and_counterparties() {
    use belladonna::application::{AnytypeMapping, FieldDirection};

    let remote = Arc::new(RemoteObjects::default());
    remote.rows.lock().unwrap().extend([
        ("category".into(), json!({"type":"category", "name":"Связь", "properties":{}})),
        ("shop".into(), json!({"type":"shop", "name":"Торговая точка", "properties":{"address":"Адрес"}})),
        ("party".into(), json!({"type":"party", "name":"Провайдер", "properties":{}})),
        ("manual".into(), json!({"type":"spending", "name":"Интернет", "properties":{
            "amount":12500, "category_ref":["category"], "store_ref":["shop"], "party_ref":["party"]
        }})),
    ]);
    let (base, server) = serve(edit_expenses_routes(remote)).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    let output = directory.path().join("export.json");
    let json_connection = app.add_json("Выгрузка", &output).await.unwrap();
    let mut config = mapped_expenses(base);
    config.mappings[0].fields.extend([
        field("category_id", "category_ref"),
        field("store_id", "store_ref"),
        field("counterparty_id", "party_ref"),
    ]);
    for (local, external) in [
        ("expense_category", "category"),
        ("store", "shop"),
        ("counterparty", "party"),
    ] {
        config.mappings.push(AnytypeMapping {
            local_type: local.into(),
            external_type: external.into(),
            fields: if local == "store" {
                vec![field("name", "name"), field("address", "address")]
            } else {
                vec![field("name", "name")]
            },
        });
    }
    config.write = false;
    for rule in &mut config.mappings {
        for field in &mut rule.fields {
            field.direction = FieldDirection::Import;
        }
    }
    let connection = app
        .save_anytype(&config, AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    app.set_selected_connections(&[json_connection, connection.connection_id])
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let report = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(report.expenses[0].category.as_deref(), Some("Связь"));
    let snapshot: Value = serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
    assert!(snapshot["expenses"][0]["store_id"].is_string());
    assert!(snapshot["expenses"][0]["counterparty_id"].is_string());
    server.abort();
}

#[tokio::test]
async fn ledger_export_requires_complete_links_and_resumes_with_the_same_bindings() {
    use axum::routing::{patch, post};

    let remote = Arc::new(RemoteObjects::default());
    let (base, server) = serve(
        Router::new()
            .route("/v2/spaces", get(spaces))
            .route("/v2/spaces/s1/types/{key}", get(object_type))
            .route("/v2/spaces/s1/objects", post(create_ledger_object))
            .route("/v2/spaces/s1/objects/{id}", patch(patch_object))
            .with_state(remote.clone()),
    )
    .await;
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(secrets.clone());
    make_ledger_fixture(&app).await;
    let mut setup = mapped_ledger(base);
    let complete = setup.mappings[2].fields.pop().unwrap();
    let saved = app
        .save_anytype(&setup, AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    app.set_selected_connections(std::slice::from_ref(&saved.connection_id))
        .await
        .unwrap();
    let status = app.sync_run().await.unwrap();
    assert_eq!(
        status.connections[0].error.as_ref().unwrap()["code"],
        "incomplete_ledger_mapping"
    );
    assert_eq!(remote.rows.lock().unwrap().len(), 0);

    setup.mappings[2].fields.push(complete);
    setup.id = Some(saved.connection_id.clone());
    setup.expected_revision = Some(saved.config_revision);
    app.save_anytype(&setup, AnytypeCredential::Saved(&saved.connection_id))
        .await
        .unwrap();
    remote
        .lose_next_create
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(app.sync_run().await.unwrap().state, "partial");
    let pending = app
        .anytype_delivery_details(&saved.connection_id)
        .await
        .unwrap();
    assert_eq!(pending["ordinal"], 2);
    assert_eq!(remote.rows.lock().unwrap().len(), 1);
    drop(app);
    let app = Application::open(directory.path(), false)
        .await
        .unwrap()
        .with_secret_store(secrets);
    app.authorize_anytype_create_retry(pending["operation_key"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_ledger_bindings(&remote);
    server.abort();
}

fn mapped_ledger(base: String) -> AnytypeDraft {
    use belladonna::application::AnytypeMapping;
    let mut config = draft(base);
    config.read = false;
    config.mappings = vec![
        AnytypeMapping {
            local_type: "ledger_account".into(),
            external_type: "test-account".into(),
            fields: vec![field("name", "name")],
        },
        AnytypeMapping {
            local_type: "ledger_transaction".into(),
            external_type: "test-transaction".into(),
            fields: vec![
                field("accounting_date", "day"),
                field("description", "note"),
            ],
        },
        AnytypeMapping {
            local_type: "posting".into(),
            external_type: "test-posting".into(),
            fields: vec![
                field("side", "note"),
                field("amount_minor", "amount"),
                field("account_id", "store_ref"),
                field("transaction_id", "parent"),
            ],
        },
    ];
    config
}

async fn make_ledger_fixture(app: &Application) -> (String, String) {
    use belladonna::application::{
        AccountDraft, AccountType, ManualTransactionDraft, PostingDraft, PostingSide,
    };
    let book = app.create_book("Дом").await.unwrap();
    let mut postings = Vec::new();
    for (name, account_type, side) in [
        ("Касса", AccountType::Asset, PostingSide::Credit),
        ("Транспорт", AccountType::Expense, PostingSide::Debit),
    ] {
        let account = app
            .configure_account(AccountDraft {
                book_id: book.id.clone(),
                name: name.into(),
                account_type,
                starts_on: "2026-03-01".into(),
                opening_minor: None,
            })
            .await
            .unwrap();
        postings.push(PostingDraft {
            account_id: account.id,
            side,
            amount_minor: 12_000,
        });
    }
    let transaction = app
        .create_manual_transaction(ManualTransactionDraft {
            book_id: book.id.clone(),
            accounting_date: "2026-03-02".into(),
            description: "Такси".into(),
            postings,
        })
        .await
        .unwrap();
    (book.id, transaction)
}

async fn create_ledger_object(
    axum::extract::State(remote): axum::extract::State<Arc<RemoteObjects>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if remote.rows.lock().unwrap().len() == 1
        && remote
            .lose_next_create
            .swap(false, std::sync::atomic::Ordering::SeqCst)
    {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
    }
    if remote.rows.lock().unwrap().is_empty() {
        remote.rows.lock().unwrap().insert("object-1".into(), body);
        return (StatusCode::CREATED, Json(json!({"id":"object-1"})));
    }
    create_object(axum::extract::State(remote), Json(body)).await
}

fn assert_ledger_bindings(remote: &RemoteObjects) {
    let objects = remote.rows.lock().unwrap();
    assert_eq!(objects.len(), 5);
    assert_eq!(objects["object-1"]["type"], "test-account");
    assert_eq!(objects["object-2"]["type"], "test-account");
    assert_eq!(objects["object-3"]["type"], "test-transaction");
    for id in ["object-4", "object-5"] {
        let object = &objects[id];
        assert_eq!(object["properties"]["parent"], json!(["object-3"]));
        assert_eq!(object["properties"]["amount"], 12_000);
        let account = object["properties"]["store_ref"][0].as_str().unwrap();
        assert_eq!(objects[account]["type"], "test-account");
    }
}

#[tokio::test]
async fn ledger_import_accepts_owned_description_and_preserves_a_concurrent_local_edit() {
    use belladonna::application::FieldDirection;

    let remote = Arc::new(RemoteObjects::default());
    let (base, server) = serve(edit_expenses_routes(remote.clone())).await;
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()));
    let (book, transaction) = make_ledger_fixture(&app).await;
    let mut setup = mapped_ledger(base);
    setup.read = true;
    setup.mappings[1].fields[1].direction = FieldDirection::Both;
    let config = app
        .save_anytype(&setup, AnytypeCredential::Input("fixture-token"))
        .await
        .unwrap();
    app.set_selected_connections(std::slice::from_ref(&config.connection_id))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    app.assign_field_owner(&transaction, "description", &config.connection_id)
        .await
        .unwrap();

    let update = |field: &str, value: &str| {
        remote.rows.lock().unwrap().get_mut("object-3").unwrap()["properties"][field] =
            json!(value);
    };
    update("note", "Из Anytype");
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let journal = app.book_journal(&book).await.unwrap();
    let applied = &journal[0];
    assert_eq!(applied.id, transaction);
    assert_eq!(applied.description, "Из Anytype");
    app.update_transaction_description(
        &book,
        &transaction,
        applied.revision,
        "Локальное изменение",
    )
    .await
    .unwrap();
    update("note", "Параллельное изменение Anytype");
    update("day", "2026-04-04");
    let status = app.sync_run().await.unwrap();
    let error = status.connections[0].error.as_ref().unwrap();
    assert_eq!(error["code"], "anytype_ledger_import_issues");
    assert_eq!(
        error["details"]["ignored_fields"],
        json!(["accounting_date"])
    );
    let conflicts = app
        .get_transaction_description_conflicts(&transaction)
        .await
        .unwrap();
    assert_eq!(conflicts[0].local_description, "Локальное изменение");
    assert_eq!(
        conflicts[0].remote_description,
        "Параллельное изменение Anytype"
    );
    let saved = app.book_journal(&book).await.unwrap();
    assert_eq!(saved[0].id, transaction);
    assert_eq!(saved[0].accounting_date, "2026-03-02");
    assert_eq!(saved[0].postings[0].id, applied.postings[0].id);
    assert_eq!(saved[0].postings[0].amount_minor, 12_000);
    assert_eq!(
        remote.rows.lock().unwrap()["object-3"]["properties"]["note"],
        "Параллельное изменение Anytype"
    );
    server.abort();
}
