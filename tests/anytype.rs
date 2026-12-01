use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::get,
};
use belladona::Result;
use belladona::application::{AnytypeCredential, AnytypeDraft, Application, SecretStore};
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
            .ok_or(belladona::Error::SecretUnavailable)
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
