#![cfg(feature = "anytype")]

use belladonna::application::{
    AnytypeCredential, AnytypeDraft, AnytypeFieldMapping, AnytypeMapping, Application,
    FieldDirection,
};
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "requires a dedicated Anytype API v2 test space and provisioned fiscal types"]
async fn live_anytype_reads_a_manual_expense_and_publishes_a_receipt_with_links() {
    let token = std::env::var("BELLADONA_TEST_ANYTYPE_TOKEN").unwrap();
    let space = std::env::var("BELLADONA_TEST_ANYTYPE_SPACE").unwrap();
    let receipt_type = std::env::var("BELLADONA_TEST_ANYTYPE_RECEIPT_TYPE").unwrap();
    let expense_type = std::env::var("BELLADONA_TEST_ANYTYPE_EXPENSE_TYPE").unwrap();
    let base = "http://127.0.0.1:31009";
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    import_fixture(&app, dir.path()).await;

    let manual = std::env::var("BELLADONA_TEST_ANYTYPE_MANUAL_ID").unwrap();
    let http = reqwest::Client::new();
    let endpoint = format!("{base}/v2/spaces/{space}");
    let field = |local: &str, external: &str, direction| AnytypeFieldMapping {
        local_field: local.to_owned(),
        external_field: external.to_owned(),
        direction,
        conversion: None,
    };
    let total = std::env::var("BELLADONA_TEST_ANYTYPE_TOTAL").unwrap();
    let amount = std::env::var("BELLADONA_TEST_ANYTYPE_AMOUNT").unwrap();
    let parent = std::env::var("BELLADONA_TEST_ANYTYPE_PARENT").unwrap();
    let draft = AnytypeDraft {
        id: None,
        expected_revision: None,
        name: "Проверка".into(),
        base_url: base.into(),
        space_id: space,
        read: true,
        write: true,
        mappings: vec![
            AnytypeMapping {
                local_type: "receipt".into(),
                external_type: receipt_type.clone(),
                fields: vec![field(
                    "reported_total_cents",
                    &total,
                    FieldDirection::Export,
                )],
            },
            AnytypeMapping {
                local_type: "expense".into(),
                external_type: expense_type.clone(),
                fields: vec![
                    field("title", "name", FieldDirection::Both),
                    field("amount_cents", &amount, FieldDirection::Both),
                    field("receipt_id", &parent, FieldDirection::Export),
                ],
            },
        ],
    };
    let saved = app
        .save_anytype(&draft, AnytypeCredential::Input(&token))
        .await
        .unwrap();
    app.set_selected_connections(&[saved.connection_id])
        .await
        .unwrap();
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "succeeded", "{run:?}");
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        26_250
    );
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    let search = |kind: String, fields: Vec<&str>| {
        let request = http
            .post(format!("{endpoint}/search"))
            .bearer_auth(&token)
            .json(&json!({"type":kind,"fields":fields}));
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let receipts = search(receipt_type, vec![&total]).await;
    let receipts = receipts["data"].as_array().unwrap();
    assert_eq!(receipts.len(), 1);
    let id = receipts[0]["id"].as_str().unwrap();
    assert_eq!(receipts[0]["properties"][&total].as_f64(), Some(25_000.0));
    let expenses = search(expense_type, vec![&parent]).await;
    let expenses = expenses["data"].as_array().unwrap();
    assert_eq!(expenses.len(), 3);
    for position in expenses.iter().filter(|row| row["id"] != manual) {
        assert_eq!(position["properties"][&parent], json!([id]));
    }
}

async fn import_fixture(app: &Application, directory: &std::path::Path) {
    let incoming = directory.join("archive.json");
    std::fs::write(&incoming, json!({
        "version":1,
        "receipts":{"check":{"key":"check","createdDate":"2026-11-28T15:22:30","totalSum":"250.00"}},
        "fiscalData":{"check":{"totalSum":25000,"operationType":1,"items":[
            {"name":"Белладона · сыр","sum":19999},{"name":"Белладона · хлеб","sum":5001}
        ]}}
    }).to_string()).unwrap();
    let archive = app
        .add_archive("Синтетический архив", "test-account")
        .await
        .unwrap();
    app.import_archive(&archive, &incoming).await.unwrap();
}
