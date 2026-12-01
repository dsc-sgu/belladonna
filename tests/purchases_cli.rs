use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn run(directory: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_belladonna"))
        .arg("--data-dir")
        .arg(directory)
        .args(["--format", "json"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].clone()
}

fn publish(data: &Path, exported: &Path) -> Value {
    let destination = run(
        data,
        &[
            "connections",
            "add",
            "json",
            "--name",
            "JSON",
            "--output",
            exported.to_str().unwrap(),
        ],
    );
    run(
        data,
        &[
            "connections",
            "select",
            destination["connection_id"].as_str().unwrap(),
        ],
    );
    run(data, &["sync", "run"]);
    serde_json::from_slice(&std::fs::read(exported).unwrap()).unwrap()
}

#[test]
fn one_purchase_can_keep_four_fiscal_positions_as_evidence() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data");
    let input = temporary.path().join("input.json");
    let exported = temporary.path().join("export.json");
    let filename = input.to_str().unwrap();
    run(&data, &["init"]);
    std::fs::write(
        &input,
        json!({"title":"Продукты", "acquired_on":"2026-03-28",
            "currency_code":"RUB", "amount_minor":100_000})
        .to_string(),
    )
    .unwrap();
    let purchase = run(&data, &["purchases", "record", "--input", filename]);

    let connection = run(
        &data,
        &[
            "connections",
            "add",
            "fns",
            "--name",
            "ФНС",
            "--account-id",
            "fixture",
        ],
    );
    std::fs::write(
        &input,
        r#"{"version":1,"receipts":{"receipt":{"createdDate":"2026-03-28T15:00:00","totalSum":"1000.00"}},
            "fiscalData":{"receipt":{"operationType":1,"items":[
                {"name":"Молоко","sum":10000},{"name":"Хлеб","sum":5000},
                {"name":"Мясо","sum":70000},{"name":"Овощи","sum":15000}]}}}"#,
    )
    .unwrap();
    run(
        &data,
        &[
            "import",
            "fns-archive",
            "--connection",
            connection["connection_id"].as_str().unwrap(),
            "--input",
            filename,
        ],
    );
    let snapshot = publish(&data, &exported);
    let receipt_id = snapshot["receipts"][0]["id"].as_str().unwrap();
    let document = run(&data, &["documents", "show", "--id", receipt_id]);
    let links: Vec<_> = document["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| json!({"kind":"receipt_item", "id": item["id"]}))
        .collect();
    std::fs::write(
        &input,
        json!({"expected_revision":1,"evidence":links}).to_string(),
    )
    .unwrap();
    let purchase_id = purchase["id"].as_str().unwrap();
    run(
        &data,
        &[
            "purchases",
            "link-evidence",
            "--id",
            purchase_id,
            "--input",
            filename,
        ],
    );

    let purchases = run(&data, &["purchases", "list"]);
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    assert_eq!(purchases[0]["id"], purchase_id);
    assert_eq!(purchases[0]["amount_minor"], 100_000);
    assert_eq!(purchases[0]["evidence"].as_array().unwrap().len(), 4);
    assert_eq!(
        run(&data, &["documents", "show", "--id", receipt_id]),
        document
    );
}
