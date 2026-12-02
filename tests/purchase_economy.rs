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

#[tokio::test]
async fn shared_evidence_has_one_amount_limit_and_deduplication_preserves_aliases() {
    use belladonna::application::{
        PurchaseAttributionPart, PurchaseEvidence, PurchaseEvidenceDraft, PurchaseIdentityDraft,
    };

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let (receipt, _) = receipt_fixture(&app, dir.path()).await;
    let item = app.get_document(&receipt).await.unwrap().items[0]
        .id
        .clone();
    let mut ids = Vec::new();
    for title in ["Покупка", "Вторая запись", "Ошибка"] {
        let purchase = app
            .record_purchase(PurchaseDraft {
                title: title.into(),
                acquired_on: "2026-03-28".into(),
                currency_code: Some("RUB".into()),
                amount_minor: 100_000,
            })
            .await
            .unwrap();
        ids.push(
            app.confirm_evidence_links(
                &purchase.id,
                PurchaseEvidenceDraft {
                    expected_revision: purchase.revision,
                    evidence: vec![PurchaseEvidence::Receipt(receipt.clone())],
                },
            )
            .await
            .unwrap(),
        );
    }
    for (purchase, amount_minor) in ids.iter().zip([60_000, 40_000]) {
        app.set_purchase_attributions(
            &purchase.id,
            purchase.revision,
            &[PurchaseAttributionPart {
                receipt_item_id: item.clone(),
                amount_minor,
            }],
        )
        .await
        .unwrap();
    }
    assert!(
        app.set_purchase_attributions(
            &ids[2].id,
            ids[2].revision,
            &[PurchaseAttributionPart {
                receipt_item_id: item,
                amount_minor: 1,
            }]
        )
        .await
        .is_err()
    );
    let candidates = app
        .get_purchase_identity_candidates(&ids[0].id)
        .await
        .unwrap();
    assert!(candidates.iter().any(|candidate| candidate.id == ids[1].id));
    let draft = PurchaseIdentityDraft {
        command_id: "confirmed-same-purchase".into(),
        alias_id: ids[1].id.clone(),
        canonical_revision: ids[0].revision + 1,
        alias_revision: ids[1].revision + 1,
    };
    let canonical = app
        .confirm_purchase_identity(&ids[0].id, &draft)
        .await
        .unwrap();
    let app = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        app.confirm_purchase_identity(&ids[0].id, &draft)
            .await
            .unwrap(),
        canonical
    );
    assert_eq!(app.get_purchase(&ids[1].id).await.unwrap().id, canonical);
    assert!(
        app.get_purchase_history()
            .await
            .unwrap()
            .iter()
            .all(|row| row.id != ids[1].id)
    );
    let parts = app.get_purchase_attributions(&canonical).await.unwrap();
    assert_eq!(parts[0].amount_minor, 100_000);
    assert_eq!(
        app.get_document(&receipt).await.unwrap().items[0].amount_minor,
        100_000
    );
}
