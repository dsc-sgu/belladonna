use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn cli_reports_from_parquet_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let run = |subcommand: &str| {
        let result = Command::new(env!("CARGO_BIN_EXE_belladonna"))
            .arg("--data-dir")
            .arg(root)
            .args(["--format", "json", subcommand])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let json: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(json["schema_version"], 3);
        json["data"].clone()
    };
    run("init");
    fs::write(
        root.join("raw/tbank/bank.ofx"),
        include_bytes!("../crates/tbank/tests/fixtures/operations.ofx"),
    )
    .unwrap();
    let imported = run("import");
    assert_eq!(imported["movements"], 2);
    assert_eq!(imported["by_class"][0]["spent"], "250.5");
    fs::rename(root.join("raw"), root.join("archived")).unwrap();
    assert_eq!(run("report"), imported);
    assert!(belladonna::Store::new(root).path().is_file());
}

#[test]
fn period_commands_count_a_receipt_once_and_validate_filters() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let store = belladonna::Store::new(root);
    store.init().unwrap();
    fs::write(
        root.join("raw/tbank/bank.ofx"),
        include_bytes!("../crates/tbank/tests/fixtures/operations.ofx"),
    )
    .unwrap();
    fs::write(root.join("raw/tbank/bank.csv"), "Имя счёта;Статус;Дата операции;Сумма в валюте счёта;Валюта счёта;MCC\nКарта;Ок;02.03.2026 00:11:12;-250,50;RUB;0742\n").unwrap();
    fs::write(root.join("raw/fns/receipt.json"), r#"[{"fiscalDriveNumber":"001","fiscalDocumentNumber":1,"fiscalSign":"003","dateTime":"2026-03-02T00:11:50","totalSum":250.50,"operationType":1,"retailPlaceAddress":"г. Москва","items":[{"sum":100,"price":100,"quantity":1},{"sum":150.50,"price":150.50,"quantity":1}]}]"#).unwrap();
    store.rebuild().unwrap();
    fs::rename(root.join("raw"), root.join("archived")).unwrap();
    let run = |args: &[&str], end: &str, success: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_belladonna"))
            .arg("--data-dir")
            .arg(root)
            .args(["--format", "json"])
            .args(args)
            .args(["--from", "2026-03-02", "--to", end])
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{output:?}");
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        json[if success { "data" } else { "error" }].clone()
    };
    let end = "2026-03-11";
    let groups = run(&["mcc"], end, true);
    assert_eq!(groups[0]["mcc"], "0742");
    assert_eq!(groups[0]["purchases"], 1);
    let purchases = run(&["purchases", "--mcc", "0742"], end, true);
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    assert_eq!(purchases[0]["has_receipt"], true);
    assert_eq!(purchases[0]["receipts"][0]["receipt_id"], "001:1:003");
    assert_eq!(purchases[0]["receipts"][0]["delta_seconds"], 38);
    assert_eq!(purchases[0]["amount"], groups[0]["spent"]);
    assert_eq!(
        run(&["products"], end, true),
        serde_json::json!([{
            "currency":"RUB", "group":{"unrecognized":null}, "lines":2, "spent":"250.5"
        }])
    );
    let flow = run(&["cashflow"], end, true);
    assert_eq!(flow[0]["income"], "10");
    assert_eq!(flow[0]["expenses"], "250.5");
    assert_eq!(flow[0]["savings"], "-240.5");
    assert!(run(&["savings"], "2026-03-02", true)[0]["savings_rate_percent"].is_null());
    assert_eq!(
        run(&["purchases", "--mcc", "none"], end, true),
        serde_json::json!([])
    );
    assert!(run(&["purchases", "--mcc", "742"], end, false)["message"].is_string());
    assert!(run(&["mcc"], "2026-03-01", false)["message"].is_string());
}
