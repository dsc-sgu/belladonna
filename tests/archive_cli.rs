use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn invoke(data: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_belladonna"))
        .args(["--data-dir", data.to_str().unwrap(), "--format", "json"])
        .args(args)
        .output()
        .unwrap()
}

fn run(data: &Path, args: &[&str]) -> Value {
    let output = invoke(data, args);
    assert!(
        output.status.success(),
        "{args:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["schema_version"], 1);
    response["data"].clone()
}

struct Fixture {
    temporary: tempfile::TempDir,
    fns: String,
}

impl Fixture {
    fn new() -> Self {
        let mut fixture = Self {
            temporary: tempfile::tempdir().unwrap(),
            fns: String::new(),
        };
        fixture.run(&["init"]);
        fixture.run(&[
            "connections",
            "add",
            "fns",
            "--name",
            "Архив ФНС",
            "--account-id",
            "fixture-account",
        ])["connection_id"]
            .as_str()
            .unwrap()
            .clone_into(&mut fixture.fns);
        let output = fixture.temporary.path().join("published.json");
        let json = fixture.run(&[
            "connections",
            "add",
            "json",
            "--name",
            "Выгрузка",
            "--output",
            output.to_str().unwrap(),
        ]);
        fixture.run(&[
            "connections",
            "select",
            json["connection_id"].as_str().unwrap(),
        ]);
        fixture
    }

    fn run(&self, args: &[&str]) -> Value {
        run(&self.temporary.path().join("data"), args)
    }

    fn import(&self, archive: &Value) -> Value {
        self.import_for(&self.fns, archive)
    }

    fn import_for(&self, connection: &str, archive: &Value) -> Value {
        let path = self.temporary.path().join("archive.json");
        std::fs::write(&path, archive.to_string()).unwrap();
        self.run(&[
            "import",
            "fns-archive",
            "--connection",
            connection,
            "--input",
            path.to_str().unwrap(),
        ])
    }

    fn other_account(&self) -> String {
        self.run(&[
            "connections",
            "add",
            "fns",
            "--name",
            "Второй архив",
            "--account-id",
            "second-account",
        ])["connection_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn published(&self) -> Value {
        let path = self.temporary.path().join("published.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
}

fn archive() -> Value {
    json!({
        "version": 1,
        "receipts": {"receipt-1": {
            "key": "receipt-1", "createdDate": "2026-11-28T15:22:30",
            "totalSum": "250.00"
        }},
        "fiscalData": {"receipt-1": {
            "totalSum": 25000, "operationType": 1,
            "items": [
                {"name": "Сыр", "sum": 19999},
                {"name": "Хлеб", "sum": 5001}
            ]
        }}
    })
}

#[test]
fn archive_reaches_json_with_a_receipt_and_two_linked_expenses() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    let result = fixture.run(&["sync", "run"]);
    assert_eq!(result["state"], "succeeded");
    assert_eq!(result["connections"][0]["write_status"], "succeeded");

    let export = fixture.published();
    assert_eq!(export["schema_version"], 1);
    let receipts = export["receipts"].as_array().unwrap();
    assert_eq!(receipts.len(), 1);
    let receipt_id = receipts[0]["id"].as_str().unwrap();
    assert_eq!(receipts[0]["reported_total_cents"], 25000);
    assert_eq!(receipts[0]["item_total_cents"], 25000);
    let expenses = export["expenses"].as_array().unwrap();
    assert_eq!(expenses.len(), 2);
    assert_ne!(
        expenses[0]["id"].as_str().unwrap(),
        expenses[1]["id"].as_str().unwrap()
    );
    assert!(
        expenses
            .iter()
            .all(|expense| expense["receipt_id"] == receipt_id)
    );
    let mut amounts: Vec<_> = expenses
        .iter()
        .map(|expense| expense["amount_cents"].as_i64().unwrap())
        .collect();
    amounts.sort_unstable();
    assert_eq!(amounts, [5001, 19999]);
}

#[test]
fn reinitializing_the_directory_keeps_the_schema_and_history() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    fixture.run(&["sync", "run"]);
    let before = fixture.published();

    let version = fixture.run(&["init"])["schema_version"].clone();
    assert_eq!(fixture.run(&["init"])["schema_version"], version);
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published(), before);
}

#[test]
fn reimporting_the_same_archive_keeps_local_ids() {
    let fixture = Fixture::new();
    assert_eq!(fixture.import(&archive())["applied"], 1);
    fixture.run(&["sync", "run"]);
    let before = fixture.published();

    let result = fixture.import(&archive());
    assert_eq!(result, json!({"applied": 0, "unchanged": 1, "skipped": 0}));
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published(), before);
}

#[test]
fn duplicate_fns_account_reports_the_existing_connection() {
    let fixture = Fixture::new();
    let output = invoke(
        &fixture.temporary.path().join("data"),
        &[
            "connections",
            "add",
            "fns",
            "--name",
            "Повтор",
            "--account-id",
            "fixture-account",
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["error"]["details"]["connection_id"], fixture.fns);
    let list = fixture.run(&["connections", "list"]);
    assert_eq!(
        list.as_array()
            .unwrap()
            .iter()
            .filter(|row| row["provider_key"] == "fns")
            .count(),
        1
    );
}

#[test]
fn an_archive_claiming_another_account_leaves_history_intact() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    fixture.run(&["sync", "run"]);
    let before = fixture.published();
    let path = fixture.temporary.path().join("foreign.json");
    std::fs::write(&path, json!({
        "version": 1, "accountId": "foreign-account",
        "receipts": {"other": {"key": "other", "createdDate": "2026-11-29T11:00:00", "totalSum": "1.00"}}
    }).to_string()).unwrap();

    let output = invoke(
        &fixture.temporary.path().join("data"),
        &[
            "import",
            "fns-archive",
            "--connection",
            &fixture.fns,
            "--input",
            path.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published(), before);
}

#[test]
fn a_receipt_without_detail_has_no_expenses() {
    let fixture = Fixture::new();
    let mut input = archive();
    input["fiscalData"] = json!({});
    fixture.import(&input);
    fixture.run(&["sync", "run"]);
    let snapshot = fixture.published();
    assert_eq!(snapshot["receipts"][0]["reported_total_cents"], 25000);
    assert_eq!(snapshot["receipts"][0]["item_total_cents"], Value::Null);
    assert_eq!(snapshot["expenses"], json!([]));
}

#[test]
fn details_arriving_later_extend_the_original_receipt() {
    let fixture = Fixture::new();
    let mut input = archive();
    let detail = std::mem::replace(&mut input["fiscalData"], json!({}));
    fixture.import(&input);
    fixture.run(&["sync", "run"]);
    let before = fixture.published();
    let id = &before["receipts"][0]["id"];

    input["fiscalData"] = detail;
    assert_eq!(fixture.import(&input)["applied"], 1);
    fixture.run(&["sync", "run"]);
    let after = fixture.published();
    assert_eq!(after["receipts"].as_array().unwrap().len(), 1);
    assert_eq!(&after["receipts"][0]["id"], id);
    assert_eq!(after["receipts"][0]["item_total_cents"], 25000);
    assert_eq!(after["expenses"].as_array().unwrap().len(), 2);
    assert!(
        after["expenses"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| &row["receipt_id"] == id)
    );
}

fn identified_archive(key: &str, sign: &str) -> Value {
    let source = archive();
    let mut header = source["receipts"]["receipt-1"].clone();
    header["key"] = json!(key);
    let mut detail = source["fiscalData"]["receipt-1"].clone();
    detail["fiscalDriveNumber"] = json!("000987654321");
    detail["fiscalDocumentNumber"] = json!(12);
    detail["fiscalSign"] = json!(sign);
    json!({"version": 1, "receipts": {key: header}, "fiscalData": {key: detail}})
}

#[test]
fn the_same_fiscal_receipt_from_two_accounts_has_one_local_representation() {
    let fixture = Fixture::new();
    let second = fixture.other_account();
    fixture.import(&identified_archive("key-1", "00123"));
    fixture.run(&["sync", "run"]);
    let first = fixture.published();

    fixture.import_for(&second, &identified_archive("other-key", "00123"));
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published(), first);
    assert_eq!(
        fixture.import_for(&second, &identified_archive("other-key", "00123"))["unchanged"],
        1
    );
}

#[test]
fn separate_receipts_are_merged_when_both_fiscal_identities_are_confirmed() {
    let fixture = Fixture::new();
    let second = fixture.other_account();
    let first = identified_archive("key-1", "00123");
    let other = identified_archive("other-key", "00123");
    for (account, mut archive) in [(&fixture.fns, first.clone()), (&second, other.clone())] {
        archive["fiscalData"] = json!({});
        fixture.import_for(account, &archive);
    }
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published()["receipts"].as_array().unwrap().len(), 2);

    fixture.import(&first);
    fixture.import_for(&second, &other);
    fixture.run(&["sync", "run"]);
    let snapshot = fixture.published();
    assert_eq!(snapshot["receipts"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["expenses"].as_array().unwrap().len(), 2);
    assert_eq!(fixture.import_for(&second, &other)["unchanged"], 1);
}

#[test]
fn different_fiscal_signs_keep_receipts_separate() {
    let fixture = Fixture::new();
    let second = fixture.other_account();
    fixture.import(&identified_archive("key-1", "00123"));
    fixture.import_for(&second, &identified_archive("other-key", "00124"));
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published()["receipts"].as_array().unwrap().len(), 2);
}

#[test]
fn a_mismatched_fiscal_total_and_item_total_are_both_preserved() {
    let fixture = Fixture::new();
    let mut input = archive();
    input["fiscalData"]["receipt-1"]["totalSum"] = json!(24999);
    fixture.import(&input);
    fixture.run(&["sync", "run"]);
    let snapshot = fixture.published();
    assert_eq!(snapshot["receipts"][0]["reported_total_cents"], 24999);
    assert_eq!(snapshot["receipts"][0]["item_total_cents"], 25000);
    assert_eq!(snapshot["receipts"][0]["total_reconciliation"], "mismatch");
}

#[tokio::test]
async fn the_report_subtracts_refunds_from_expenses() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    let mut refund = identified_archive("refund", "123");
    refund["fiscalData"]["refund"]["totalSum"] = json!(5001);
    refund["fiscalData"]["refund"]["operationType"] = json!(2);
    refund["fiscalData"]["refund"]["items"] = json!([{"name":"Хлеб","sum":5001}]);
    fixture.import(&refund);

    let app =
        belladonna::application::Application::open(&fixture.temporary.path().join("data"), false)
            .await
            .unwrap();
    let report = app.get_expense_report(None, None).await.unwrap();
    assert_eq!(report.total_cents, 19999);
    assert_eq!(report.expenses.len(), 3);
}

#[test]
fn receipt_prices_compare_medians_and_report_coverage() {
    let fixture = Fixture::new();
    let product = "Яблоки весовые";
    fixture.import(&json!({
        "version": 1,
        "receipts": {
            "base": {"createdDate": "2026-01-31T23:59:59", "totalSum": "40.00"},
            "current": {"createdDate": "2026-02-28T23:59:59", "totalSum": "76.00"},
            "mismatch": {"createdDate": "2026-02-01T00:00:00", "totalSum": "29.99"},
            "refund": {"createdDate": "2026-02-28T12:00:00", "totalSum": "20.00"},
            "outside": {"createdDate": "2026-03-01T00:00:00", "totalSum": "10.00"}
        },
        "fiscalData": {
            "base": {"operationType": 1, "totalSum": 4000, "items": [
                {"name": product, "quantity": 500, "price": 100, "sum": 1500},
                {"name": product, "quantity": 500, "price": 100, "sum": 2500}
            ]},
            "current": {"operationType": 1, "totalSum": 7600, "items": [
                {"name": product, "quantity": "500", "price": 100, "sum": 2500},
                {"name": product, "quantity": "500.0", "price": 100, "sum": 3500},
                {"name": product, "sum": 600},
                {"name": product, "quantity": 0, "sum": 900},
                {"name": "яблоки весовые", "quantity": 500, "sum": 100}
            ]},
            "mismatch": {"operationType": 1, "totalSum": 2999, "items": [
                {"name": product, "quantity": 500, "sum": 3000}
            ]},
            "refund": {"operationType": 2, "totalSum": 2000, "items": [
                {"name": product, "quantity": 500, "sum": 2000}
            ]},
            "outside": {"operationType": 1, "totalSum": 1000, "items": [
                {"name": product, "quantity": 500, "sum": 1000}
            ]}
        }
    }));

    let history_args = [
        "prices",
        "--product",
        product,
        "--quantity-unit",
        "g",
        "--from",
        "2026-02-01",
        "--to",
        "2026-02-28",
    ];
    let history = fixture.run(&history_args);
    assert!(history["baseline"].is_null());
    assert!(history["change_percent"].is_null());

    let report = fixture.run(
        &[
            &history_args[..],
            &[
                "--baseline-from",
                "2026-01-01",
                "--baseline-to",
                "2026-01-31",
            ],
        ]
        .concat(),
    );
    assert_eq!(report["unit"], "kg");
    assert_eq!(report["period"], history["period"]);
    assert_eq!(
        report["period"]["coverage"],
        json!({
            "candidate_lines": 5, "observed_lines": 2,
            "candidate_amount_minor": 10500, "observed_amount_minor": 6000
        })
    );
    assert_eq!(report["baseline"]["coverage"]["observed_lines"], 2);
    assert_eq!(report["period"]["observations"][0]["quantity"], json!(0.5));
    assert_eq!(
        report["period"]["observations"][0]["price_minor_per_unit"],
        json!(5000.0)
    );
    assert_eq!(
        report["baseline"]["median_price_minor_per_unit"],
        json!(4000.0)
    );
    assert_eq!(
        report["period"]["median_price_minor_per_unit"],
        json!(6000.0)
    );
    assert_eq!(report["change_percent"], json!(50.0));
}

#[test]
fn reordered_receipt_items_keep_their_ids() {
    let fixture = Fixture::new();
    let mut input = archive();
    fixture.import(&input);
    fixture.run(&["sync", "run"]);
    let before = fixture.published();
    input["fiscalData"]["receipt-1"]["items"]
        .as_array_mut()
        .unwrap()
        .reverse();
    fixture.import(&input);
    fixture.run(&["sync", "run"]);
    let after = fixture.published();

    assert_eq!(after["expenses"][0]["id"], before["expenses"][1]["id"]);
    assert_eq!(after["expenses"][1]["id"], before["expenses"][0]["id"]);
}

#[test]
fn the_export_preserves_fiscal_data_and_resolves_the_shop_for_positions() {
    let fixture = Fixture::new();
    let mut input = identified_archive("r", "00123");
    let detail = &mut input["fiscalData"]["r"];
    detail["dateTime"] = json!("2026-11-28T15:22:30");
    detail["user"] = json!("ИП Иванов");
    detail["userInn"] = json!("000012345678");
    detail["retailPlace"] = json!("Магазин у дома");
    detail["retailPlaceAddress"] = json!("ул. Садовая, 1");
    detail["items"][0]["quantity"] = json!(1.25);
    detail["items"][0]["price"] = json!(15999);
    fixture.import(&input);
    fixture.run(&["sync", "run"]);
    let snapshot = fixture.published();
    let receipt = &snapshot["receipts"][0];
    assert_eq!(receipt["occurred_at"], "2026-11-28T15:22:30.000000000");
    assert_eq!(receipt["fiscal_operation"], "sale");
    assert_eq!(receipt["fiscal_drive_number"], "000987654321");
    assert_eq!(receipt["seller"]["name"], "ИП Иванов");
    assert_eq!(receipt["store_name"], "Магазин у дома");
    assert_eq!(receipt["store_address"], "ул. Садовая, 1");
    let position = &snapshot["expenses"][0];
    assert_eq!(position["title"], "Сыр");
    assert_eq!(position["quantity_decimal"], "1.25");
    assert_eq!(position["unit_price_cents"], 15999);
    assert_eq!(position["store_id"], receipt["store_id"]);
    assert_eq!(snapshot["expenses"][1]["store_id"], receipt["store_id"]);
}

#[test]
fn the_selected_connections_are_persisted_and_an_invalid_selection_is_atomic() {
    let fixture = Fixture::new();
    let before = fixture.run(&["connections", "list"]);
    assert_eq!(
        before
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["selected"] == true)
            .count(),
        1
    );
    let output = invoke(
        &fixture.temporary.path().join("data"),
        &["connections", "select", "unknown"],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(fixture.run(&["connections", "list"]), before);
    fixture.run(&["connections", "select", "--none"]);
    let output = invoke(&fixture.temporary.path().join("data"), &["sync", "run"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn a_new_process_can_query_the_latest_run_or_its_id() {
    let fixture = Fixture::new();
    assert_eq!(fixture.run(&["sync", "status"]), Value::Null);
    let result = fixture.run(&["sync", "run"]);
    let id = result["run_id"].as_str().unwrap();
    assert_eq!(fixture.run(&["sync", "status"]), result);
    assert_eq!(fixture.run(&["sync", "status", id]), result);
}

#[test]
fn a_new_destination_starts_with_the_saved_history() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    fixture.run(&["sync", "run"]);
    let known = fixture.published();

    let new_file = fixture.temporary.path().join("second.json");
    let destination = fixture.run(&[
        "connections",
        "add",
        "json",
        "--name",
        "Вторая выгрузка",
        "--output",
        new_file.to_str().unwrap(),
    ]);
    fixture.run(&[
        "connections",
        "select",
        destination["connection_id"].as_str().unwrap(),
    ]);
    fixture.run(&["sync", "run"]);
    let new_export: Value = serde_json::from_slice(&std::fs::read(new_file).unwrap()).unwrap();
    assert_eq!(new_export, known);
}

#[test]
fn a_destination_that_was_not_selected_catches_up_after_selection() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    fixture.run(&["sync", "run"]);
    let before = fixture.published();
    let new_file = fixture.temporary.path().join("second.json");
    let destination = fixture.run(&[
        "connections",
        "add",
        "json",
        "--name",
        "Вторая выгрузка",
        "--output",
        new_file.to_str().unwrap(),
    ]);
    let new_id = destination["connection_id"].as_str().unwrap();
    fixture.run(&["connections", "select", new_id]);
    fixture.run(&["sync", "run"]);

    let list = fixture.run(&["connections", "list"]);
    let old_id = list
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Выгрузка")
        .unwrap()["connection_id"]
        .as_str()
        .unwrap();
    fixture.run(&["connections", "select", old_id]);
    fixture.import(&identified_archive("next", "123"));
    fixture.run(&["sync", "run"]);
    let saved: Value = serde_json::from_slice(&std::fs::read(&new_file).unwrap()).unwrap();
    assert_eq!(saved, before);

    fixture.run(&["connections", "select", new_id]);
    fixture.run(&["sync", "run"]);
    let saved: Value = serde_json::from_slice(&std::fs::read(new_file).unwrap()).unwrap();
    assert_eq!(saved, fixture.published());
    assert_eq!(saved["receipts"].as_array().unwrap().len(), 2);
}

#[test]
fn one_failed_destination_does_not_stop_an_independent_destination() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    let path = fixture.temporary.path().join("missing/failed.json");
    fixture.run(&[
        "connections",
        "add",
        "json",
        "--name",
        "Аварийная выгрузка",
        "--output",
        path.to_str().unwrap(),
    ]);
    let list = fixture.run(&["connections", "list"]);
    let ids: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["provider_key"] == "json")
        .map(|row| row["connection_id"].as_str().unwrap())
        .collect();
    fixture.run(&["connections", "select", ids[0], ids[1]]);

    let result = invoke(&fixture.temporary.path().join("data"), &["sync", "run"]);
    assert_eq!(result.status.code(), Some(3));
    let response: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(response["data"]["connections"][0]["write_status"], "failed");
    assert_eq!(
        response["data"]["connections"][1]["write_status"],
        "succeeded"
    );
    assert_eq!(fixture.published()["receipts"].as_array().unwrap().len(), 1);
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    fixture.run(&["sync", "run"]);
    let recovered: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(recovered, fixture.published());
}

#[cfg(unix)]
#[test]
fn failed_file_publication_leaves_the_previous_snapshot_readable() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    fixture.import(&archive());
    fixture.run(&["sync", "run"]);
    let before = fixture.published();
    fixture.import(&identified_archive("next", "123"));

    let directory = fixture.temporary.path();
    let permissions = std::fs::metadata(directory).unwrap().permissions();
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o500)).unwrap();
    // Privileged runners bypass mode bits and cannot reproduce this OS failure.
    if tempfile::NamedTempFile::new_in(directory).is_ok() {
        std::fs::set_permissions(directory, permissions).unwrap();
        return;
    }
    let result = invoke(&directory.join("data"), &["sync", "run"]);
    std::fs::set_permissions(directory, permissions).unwrap();

    assert_eq!(result.status.code(), Some(1));
    assert_eq!(fixture.published(), before);
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published()["receipts"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_sqlite_constraint_failure_rolls_back_the_whole_archive_batch() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    fixture.run(&["sync", "run"]);
    let before = fixture.published();
    let db = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(fixture.temporary.path().join("data/belladonna.sqlite")),
    )
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_test_item BEFORE INSERT ON expenses
                 WHEN NEW.title = 'Отказ тестового стенда'
                 BEGIN SELECT RAISE(ABORT, 'fixture constraint'); END",
    )
    .execute(&db)
    .await
    .unwrap();

    let mut batch = identified_archive("1-valid", "123");
    let invalid = identified_archive("2-invalid", "124");
    batch["receipts"]["2-invalid"] = invalid["receipts"]["2-invalid"].clone();
    batch["fiscalData"]["2-invalid"] = invalid["fiscalData"]["2-invalid"].clone();
    batch["fiscalData"]["2-invalid"]["items"][0]["name"] = json!("Отказ тестового стенда");
    let path = fixture.temporary.path().join("batch.json");
    std::fs::write(&path, batch.to_string()).unwrap();
    let output = invoke(
        &fixture.temporary.path().join("data"),
        &[
            "import",
            "fns-archive",
            "--connection",
            &fixture.fns,
            "--input",
            path.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published(), before);

    sqlx::query("DROP TRIGGER reject_test_item")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(fixture.import(&batch)["applied"], 2);
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published()["receipts"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn the_report_lists_unallocated_receipts_separately_from_expenses() {
    let fixture = Fixture::new();
    let mut input = archive();
    input["fiscalData"] = json!({});
    fixture.import(&input);
    let app =
        belladonna::application::Application::open(&fixture.temporary.path().join("data"), false)
            .await
            .unwrap();
    let report = app
        .get_expense_report(Some("2026-11-28"), Some("2026-11-28"))
        .await
        .unwrap();
    assert_eq!(report.total_cents, 0);
    assert_eq!(report.unallocated_receipts.len(), 1);
    assert_eq!(report.unallocated_receipts[0].reported_total_cents, 25000);
    assert!(
        app.get_expense_report(Some("2026-11-29"), None)
            .await
            .unwrap()
            .unallocated_receipts
            .is_empty()
    );
}

#[test]
fn the_cli_reopens_a_database_saved_under_its_previous_filename() {
    let fixture = Fixture::new();
    fixture.import(&archive());
    fixture.run(&["sync", "run"]);
    let old = fixture.published();
    let data = fixture.temporary.path().join("data");
    for suffix in ["", "-wal", "-shm"] {
        let path = data.join(format!("belladonna.sqlite{suffix}"));
        if path.exists() {
            std::fs::rename(path, data.join(format!("belladona.sqlite{suffix}"))).unwrap();
        }
    }

    fixture.run(&["init"]);
    fixture.run(&["sync", "run"]);
    assert_eq!(fixture.published(), old);
    assert!(!data.join("belladonna.sqlite").exists());
}

#[test]
fn the_sqlite_database_cannot_be_chosen_as_a_json_file() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    run(data, &["init"]);
    let path = data.join("belladonna.sqlite");
    let result = invoke(
        data,
        &[
            "connections",
            "add",
            "json",
            "--name",
            "JSON",
            "--output",
            path.to_str().unwrap(),
        ],
    );
    assert_eq!(result.status.code(), Some(2));
    assert_eq!(run(data, &["connections", "list"]), json!([]));
}

#[test]
fn a_fiscal_return_has_document_items_with_their_original_amounts() {
    let fixture = Fixture::new();
    let mut input = archive();
    input["fiscalData"]["receipt-1"]["operationType"] = json!(2);
    input["fiscalData"]["receipt-1"]["ecashTotalSum"] = json!("199.99");
    fixture.import(&input);
    fixture.run(&["sync", "run"]);
    let snapshot = fixture.published();
    let receipt_id = snapshot["receipts"][0]["id"].as_str().unwrap();

    let document = fixture.run(&["documents", "show", "--id", receipt_id]);
    assert_eq!(document["receipt"]["id"], receipt_id);
    assert_eq!(document["receipt"]["fiscal_operation"], "sale_return");
    assert_eq!(document["currency_code"], "RUB");
    assert_eq!(document["items"][0]["amount_minor"], 19999);
    assert_eq!(document["items"][1]["amount_minor"], 5001);
    assert_eq!(document["items"][0]["id"], snapshot["expenses"][0]["id"]);
    assert_eq!(
        document["settlements"],
        json!([{"method":"electronic","amount_minor":19999}])
    );
    assert_eq!(document["sources"].as_array().unwrap().len(), 2);
    assert_eq!(snapshot["expenses"][0]["amount_cents"], -19999);
}
