use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn run(data: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_belladona"))
        .args(["--data-dir", data.to_str().unwrap(), "--format", "json"])
        .args(args)
        .output()
        .unwrap();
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

#[test]
fn archive_reaches_json_with_a_receipt_and_two_linked_expenses() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data");
    let archive = temporary.path().join("archive.json");
    let published = temporary.path().join("published.json");
    std::fs::write(
        &archive,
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
        .to_string(),
    )
    .unwrap();

    run(&data, &["init"]);
    let fns = run(
        &data,
        &[
            "connections",
            "add",
            "fns",
            "--name",
            "Архив ФНС",
            "--account-id",
            "fixture-account",
        ],
    );
    let json_connection = run(
        &data,
        &[
            "connections",
            "add",
            "json",
            "--name",
            "Выгрузка",
            "--output",
            published.to_str().unwrap(),
        ],
    );
    run(
        &data,
        &[
            "import",
            "fns-archive",
            "--connection",
            fns["connection_id"].as_str().unwrap(),
            "--input",
            archive.to_str().unwrap(),
        ],
    );
    run(
        &data,
        &[
            "connections",
            "select",
            json_connection["connection_id"].as_str().unwrap(),
        ],
    );
    let result = run(&data, &["sync", "run"]);
    assert_eq!(result["state"], "succeeded");
    assert_eq!(result["connections"][0]["write_status"], "succeeded");

    let export: Value = serde_json::from_slice(&std::fs::read(published).unwrap()).unwrap();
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
