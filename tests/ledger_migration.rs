use belladonna::application::Application;
use sqlx::migrate::Migrator;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{SqlitePool, raw_sql};
use std::path::Path;

async fn previous_database(directory: &Path, version: u32) -> SqlitePool {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let migrations = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let name = name.to_str().unwrap();
        if name.split_once('_').unwrap().0.parse::<u32>().unwrap() <= version {
            std::fs::copy(entry.path(), migrations.path().join(name)).unwrap();
        }
    }
    let pool = SqlitePool::connect_with(
        SqliteConnectOptions::new()
            .filename(directory.join("belladona.sqlite"))
            .create_if_missing(true),
    )
    .await
    .unwrap();
    Migrator::new(migrations.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    pool
}

#[rstest::rstest]
#[case(4)]
#[case(5)]
#[tokio::test]
async fn upgrading_preserves_history_and_records_only_proven_currency_and_payment_amounts(
    #[case] previous_version: u32,
) {
    let directory = tempfile::tempdir().unwrap();
    let pool = previous_database(directory.path(), 4).await;
    raw_sql(
        r#"
        INSERT INTO connections(id, provider_key, name, read_enabled, write_enabled)
        VALUES ('fns', 'fns', 'ФНС', 1, 0), ('anytype', 'anytype', 'Anytype', 1, 1);
        INSERT INTO entities(id, kind) VALUES ('receipt', 'receipt'), ('item', 'expense'),
          ('bread', 'expense'), ('manual', 'expense'), ('payment', 'payment');
        INSERT INTO receipts(id, occurred_at, reported_total_cents, item_total_cents, detail_state, fiscal_json)
        VALUES ('receipt', '2026-03-28T15:00:00', 25000, 25000, 'available', '{"ecashTotalSum":199.99}');
        INSERT INTO expenses(id, origin_kind, title, expense_date, amount_cents, receipt_id, receipt_position)
        VALUES ('item', 'receipt_item', 'Сыр', '2026-03-28', 19999, 'receipt', 1),
          ('bread', 'receipt_item', 'Хлеб', '2026-03-28', 5001, 'receipt', 2),
          ('manual', 'standalone', 'Интернет', '2026-03-29', 60000, NULL, NULL);
        INSERT INTO entity_bindings(id, connection_id, external_type, external_id, entity_id)
        VALUES ('binding', 'fns', 'receipt', 'external', 'receipt');
        INSERT INTO payment_operations(id, occurred_at, amount_cents, direction, account_ref)
        VALUES ('payment', '2026-03-28', 25000, 'outgoing', 'legacy-account');
        INSERT INTO payment_expenses VALUES ('payment', 'item', 100);
        INSERT INTO delivery_plans(id, connection_id, destination_scope, config_revision, batch_kind, state, created_at)
        VALUES ('plan', 'anytype', 'space', 1, 'snapshot', 'pending', 100);
        INSERT INTO delivery_operations(operation_key, plan_id, ordinal, state, payload_json, request_json, updated_at)
        VALUES ('operation', 'plan', 1, 'unknown', '{}', '{}', 100);
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    if previous_version == 5 {
        previous_database(directory.path(), previous_version)
            .await
            .close()
            .await;
    }

    let app = Application::open(directory.path(), false).await.unwrap();
    assert_eq!(app.schema_version().await.unwrap(), 13);
    assert_eq!(
        app.get_expense_report(None, None)
            .await
            .unwrap()
            .total_cents,
        85000
    );
    let document = app.get_document("receipt").await.unwrap();
    assert_eq!(document.currency_code.as_deref(), Some("RUB"));
    assert_eq!(document.items[0].id, "item");
    assert_eq!(document.items[1].amount_minor, 5001);
    assert_eq!(document.settlements[0].amount_minor, 19999);
    drop(app);
    let pool = SqlitePool::connect_with(
        SqliteConnectOptions::new().filename(directory.path().join("belladona.sqlite")),
    )
    .await
    .unwrap();
    let receipt: (String, i64, String) = sqlx::query_as(
        "SELECT currency_code, electronic_amount_minor, entity_id
         FROM receipts JOIN entity_bindings ON entity_id = receipts.id WHERE receipts.id = 'receipt'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(receipt, ("RUB".into(), 19999, "receipt".into()));
    let currencies: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT id, currency_code FROM expenses ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        currencies,
        vec![
            ("bread".into(), Some("RUB".into())),
            ("item".into(), Some("RUB".into())),
            ("manual".into(), None),
        ]
    );
    let legacy: (String, String, i64) = sqlx::query_as(
        "SELECT account_ref, expense_id, confirmed_at FROM payment_operations
         JOIN payment_expenses ON payment_id = payment_operations.id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(legacy, ("legacy-account".into(), "item".into(), 100));
    let pending: (String, String) = sqlx::query_as(
        "SELECT plan_id, state FROM delivery_operations WHERE operation_key = 'operation'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending, ("plan".into(), "unknown".into()));
    assert!(!directory.path().join("belladonna.sqlite").exists());
}

#[tokio::test]
async fn new_fns_import_preserves_exact_electronic_amounts_and_purchase_currency() {
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true).await.unwrap();
    let connection = app.add_archive("Архив", "fixture-account").await.unwrap();
    let archive = directory.path().join("archive.json");
    std::fs::write(
        &archive,
        r#"{
            "version": 1,
            "receipts": {
                "decimal": {"createdDate":"2026-03-28T15:00:00","totalSum":"250.00"},
                "unknown": {"createdDate":"2026-03-28T15:00:00","totalSum":"250.00"},
                "cash": {"createdDate":"2026-03-28T15:00:00","totalSum":"250.00"}
            },
            "fiscalData": {
                "decimal": {"ecashTotalSum":199.99,"items":[{"name":"Сыр","sum":25000}]},
                "unknown": {"ecashTotalSum":19999},
                "cash": {"ecashTotalSum":0}
            }
        }"#,
    )
    .unwrap();
    app.import_archive(&connection, &archive).await.unwrap();

    let pool = SqlitePool::connect_with(
        SqliteConnectOptions::new().filename(directory.path().join("belladonna.sqlite")),
    )
    .await
    .unwrap();
    let payment_facts: Vec<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT external_id, currency_code, electronic_amount_minor
         FROM receipts JOIN entity_bindings ON entity_id = receipts.id ORDER BY external_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        payment_facts,
        vec![
            ("cash".into(), "RUB".into(), Some(0)),
            ("decimal".into(), "RUB".into(), Some(19999)),
            ("unknown".into(), "RUB".into(), None),
        ]
    );
    let currency: String = sqlx::query_scalar("SELECT currency_code FROM expenses")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(currency, "RUB");
}
