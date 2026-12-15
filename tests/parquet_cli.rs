#![cfg(not(feature = "legacy-sqlite"))]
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
        assert_eq!(json["schema_version"], 2);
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
    assert!(!root.join("belladona.sqlite").exists());
    assert!(!root.join("belladonna.sqlite").exists());
}
