use belladonna::application::{Application, PurchaseDraft};
use serde_json::{Value, json};

#[tokio::test]
async fn purchase_annotations_and_confirmed_shop_keep_the_original_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let (receipt, original) = receipt_fixture(&app, dir.path()).await;
    let purchase = app
        .record_purchase(PurchaseDraft {
            title: "Покупка".into(),
            acquired_on: "2026-03-28".into(),
            currency_code: Some("RUB".into()),
            amount_minor: 100_000,
        })
        .await
        .unwrap();
    let labels = ["Продукты".to_owned(), "Отпуск".to_owned()];
    app.set_purchase_annotations(&purchase.id, purchase.revision, &labels)
        .await
        .unwrap();
    assert!(
        app.link_receipt_shop_counterparty(&receipt, "unknown")
            .await
            .is_err()
    );
    let owner = app
        .register_counterparty("Подтверждённый оператор")
        .await
        .unwrap();
    app.link_receipt_shop_counterparty(&receipt, &owner)
        .await
        .unwrap();

    let app = Application::open(dir.path(), false).await.unwrap();
    let annotated = app.get_purchase(&purchase.id).await.unwrap();
    assert_eq!(annotated.annotations, ["Отпуск", "Продукты"]);
    let document = app.get_document(&receipt).await.unwrap();
    assert_eq!(
        document.shop_counterparty_id.as_deref(),
        Some(owner.as_str())
    );
    assert_eq!(serde_json::to_value(document.receipt).unwrap(), original);
    assert_eq!(
        app.get_purchase_history().await.unwrap()[0].annotations,
        annotated.annotations
    );
}

async fn receipt_fixture(app: &Application, dir: &std::path::Path) -> (String, Value) {
    let connection = app.add_archive("Архив", "fixture").await.unwrap();
    let path = dir.join("archive.json");
    std::fs::write(&path, json!({
        "version":1,
        "receipts": {"receipt":{"createdDate":"2026-03-28T15:00:00","totalSum":"1000.00"}},
        "fiscalData":{"receipt":{"operationType":1, "user":"Исходное имя", "userInn":"1234567890",
            "retailPlace":"Магазин", "retailPlaceAddress":"Адрес", "items":[{"name":"Товар","sum":100_000}]}}
    }).to_string()).unwrap();
    app.import_archive(&connection, &path).await.unwrap();
    let report = app.get_expense_report(None, None).await.unwrap();
    let id = report.expenses[0].receipt_id.clone().unwrap();
    let original = serde_json::to_value(app.get_document(&id).await.unwrap().receipt).unwrap();
    (id, original)
}
