use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn run(data: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_belladonna"))
        .args(["--data-dir", data.to_str().unwrap(), "--format", "json"])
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

#[test]
fn cli_posts_a_saved_statement_and_opens_its_reconciled_source() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    run(data, &["init"]);
    import_statement(data);
    let books = run(data, &["ledger", "books", "create", "--name", "Дом"]);
    let book = books["id"].as_str().unwrap();
    assert_eq!(run(data, &["ledger", "books", "list"])[0]["id"], book);
    let account = configure_account(data, book);
    let rows = run(data, &["ledger", "bank-entries", "list"]);
    let bank = rows[0]["bank_account_id"].as_str().unwrap();
    let entry = rows[0]["id"].as_str().unwrap();
    run(
        data,
        &[
            "ledger",
            "accounts",
            "map-bank",
            "--book",
            book,
            "--bank-account",
            bank,
            "--account",
            account["id"].as_str().unwrap(),
        ],
    );
    let entries_file = data.join("entries.json");
    std::fs::write(&entries_file, json!([entry]).to_string()).unwrap();
    let posted = run(
        data,
        &[
            "ledger",
            "accounts",
            "post-saved",
            "--book",
            book,
            "--bank-account",
            bank,
            "--input",
            entries_file.to_str().unwrap(),
        ],
    );
    let movement = posted[0].as_str().unwrap();
    let sources = run(
        data,
        &[
            "ledger",
            "transactions",
            "sources",
            "--book",
            book,
            "--id",
            movement,
        ],
    );
    let posting = sources[0]["posting_id"].as_str().unwrap();
    run(
        data,
        &[
            "ledger",
            "postings",
            "reconcile",
            "--book",
            book,
            "--posting",
            posting,
            "--bank-entry",
            entry,
        ],
    );
    let sources = run(
        data,
        &[
            "ledger",
            "transactions",
            "sources",
            "--book",
            book,
            "--id",
            movement,
        ],
    );
    assert!(sources[0]["reconciled_at"].is_i64());
    assert_eq!(sources[0]["entry"]["id"], entry);
    let report = run(
        data,
        &[
            "ledger",
            "report",
            "--book",
            book,
            "--from",
            "2026-03-01",
            "--to",
            "2026-03-31",
        ],
    );
    assert_eq!(report["total_minor"], 0);

    let savings = run(
        data,
        &[
            "ledger",
            "savings-rate",
            "--book",
            book,
            "--base-from",
            "2026-03-01",
            "--base-to",
            "2026-03-31",
            "--comparison-from",
            "2026-04-01",
            "--comparison-to",
            "2026-04-30",
        ],
    );
    assert_eq!(savings["base"]["income_minor"], 0);
    assert_eq!(savings["base"]["expense_minor"], 0);
    assert_eq!(savings["comparison"]["from"], "2026-04-01");
    assert_eq!(savings["base"].get("savings_rate"), Some(&Value::Null));
    assert_eq!(savings.get("change_pp"), Some(&Value::Null));
    assert_eq!(savings.get("income_contribution_pp"), Some(&Value::Null));
}

fn import_statement(data: &Path) {
    let statement = data.join("bank.ofx");
    std::fs::write(&statement, concat!(
        "<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>RUB",
        "<BANKACCTFROM><BANKID>fixture<ACCTID>42</BANKACCTFROM>",
        "<BANKTRANLIST><STMTTRN><DTPOSTED>20260328<TRNAMT>-250.00<FITID>late</STMTTRN></BANKTRANLIST>",
        "</STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>",
    )).unwrap();
    let connection = run(
        data,
        &[
            "connections",
            "add",
            "ofx",
            "--name",
            "Выписка",
            "--input",
            statement.to_str().unwrap(),
        ],
    );
    run(
        data,
        &[
            "connections",
            "select",
            connection["connection_id"].as_str().unwrap(),
        ],
    );
    run(data, &["sync", "run"]);
    std::fs::remove_file(statement).unwrap();
}

fn configure_account(data: &Path, book: &str) -> Value {
    let account_draft = data.join("account.json");
    std::fs::write(
        &account_draft,
        json!({
            "book_id": book, "name":"Банк", "account_type":"asset", "starts_on":"2026-03-01",
            "opening_minor":100_000,
        })
        .to_string(),
    )
    .unwrap();
    run(
        data,
        &[
            "ledger",
            "accounts",
            "configure",
            "--input",
            account_draft.to_str().unwrap(),
        ],
    )
}
