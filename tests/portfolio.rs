use belladonna::finance::{Decimal, Store};
use std::fs;

const PORTFOLIO: &str = include_str!("fixtures/portfolio.json");

fn fixture() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.init().unwrap();
    fs::write(dir.path().join("raw/portfolio/first.json"), PORTFOLIO).unwrap();
    (dir, store)
}

#[test]
fn trade_commission_and_dividend_tax_change_positions_not_spending() {
    let (dir, store) = fixture();
    fs::write(dir.path().join("raw/portfolio/again.json"), PORTFOLIO).unwrap();
    let report = store.rebuild().unwrap();
    assert_eq!(report.operations, 5);
    assert_eq!(report.movements, 9);
    assert!(report.by_class.is_empty());
    assert!(report.by_mcc.is_empty());
    assert!(report.by_category.is_empty());
    let db = store.connection().unwrap();
    let mut query = db
        .prepare("SELECT account_id, asset_id, quantity::VARCHAR FROM positions ORDER BY ALL")
        .unwrap();
    let positions: Vec<(String, String, String)> = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<duckdb::Result<_>>()
        .unwrap();
    assert_eq!(
        positions,
        [
            (
                "broker".into(),
                "RU0009029540".into(),
                "100.000000000000000000".into()
            ),
            (
                "broker".into(),
                "RUB".into(),
                "21029.000000000000000000".into()
            ),
            ("cash".into(), "ETH".into(), "0.123456789012345678".into()),
        ]
    );
    let trade: String = db.query_row("SELECT trade.id FROM operations WHERE trade.execution_price = 320 AND trade.settlement_date = DATE '2026-02-04'", [], |row| row.get(0)).unwrap();
    assert_eq!(trade, "broker-001");
}

#[test]
fn a_broken_batch_never_publishes_a_partial_snapshot() {
    let (dir, store) = fixture();
    store.rebuild().unwrap();
    let previous = store.path();
    for bad in [
        PORTFOLIO.replace("0.123456789012345678", "0.1234567890123456789"),
        PORTFOLIO.replace("\"-16\"", "-16"),
        PORTFOLIO.replace("\"asset_id\": \"ETH\"", "\"asset_id\": \"unknown\""),
        PORTFOLIO.replace("\"account_id\": \"broker\"", "\"account_id\": \"unknown\""),
    ] {
        fs::write(dir.path().join("raw/portfolio/first.json"), bad).unwrap();
        assert!(store.rebuild().is_err());
        assert_eq!(store.path(), previous);
    }
    assert_eq!(store.report().unwrap().operations, 5);
}

#[test]
fn purchase_with_a_commission_counts_only_the_principal_and_matches_one_receipt() {
    let (dir, store) = fixture();
    fs::write(dir.path().join("raw/portfolio/second.json"),r#"{
        "operations":[{"id":"store","kind":"purchase","occurred_at":"2026-03-02T00:11:10+03:00", "mcc":"5411", "movements":[
        {"asset_id":"RUB","account_id":"cash","quantity":"-250.50"},
        {"asset_id":"RUB","account_id":"cash","quantity":"-1.50","kind":"commission"}]}]}
    "#).unwrap();
    fs::write(dir.path().join("raw/fns/receipt.json"),r#"[{"fiscalDriveNumber":"001","fiscalDocumentNumber":1,"fiscalSign":"003","dateTime":"2026-03-02T00:11:50","totalSum":250.50,"operationType":1,"retailPlaceAddress":"г. Москва","items":[{"name":"Tea","sum":250.50,"price":250.50,"quantity":1}]}]"#).unwrap();
    let report = store.rebuild().unwrap();
    assert_eq!(report.receipts, 1);
    assert_eq!(report.by_class[0].spent, Decimal::new(2505, 1));
    assert_eq!(report.by_mcc[0].spent, Decimal::new(2505, 1));
}

#[test]
fn current_snapshot_switches_all_five_files_without_changing_an_open_session() {
    let (dir, store) = fixture();
    fs::write(
        dir.path().join("raw/tbank/bank.ofx"),
        include_bytes!("../crates/tbank/tests/fixtures/operations.ofx"),
    )
    .unwrap();
    let summary = store.rebuild().unwrap();
    assert_eq!(summary.operations, 7);
    assert_eq!(summary.by_class[0].spent, Decimal::new(2505, 1));
    let previous = store.connection().unwrap();
    let first = store.path();
    fs::remove_file(dir.path().join("raw/portfolio/first.json")).unwrap();
    let modified = PORTFOLIO.replace("325.25", "335.25");
    store
        .rebuild_with(serde_json::from_str(&modified).unwrap())
        .unwrap();
    assert_ne!(first, store.path());
    let price = |db: &duckdb::Connection| -> String {
        db.query_row("SELECT max(price)::VARCHAR FROM prices", [], |row| {
            row.get(0)
        })
        .unwrap()
    };
    assert_eq!(price(&previous), "325.250000000000000000");
    assert_eq!(
        price(&store.connection().unwrap()),
        "335.250000000000000000"
    );
}

#[test]
fn historical_valuation_never_uses_future_movements_or_quotes() {
    let (_dir, store) = fixture();
    store.rebuild().unwrap();
    let at = |instant: &str| {
        store
            .positions("RUB", Some(instant.parse().unwrap()))
            .unwrap()
    };
    let unpriced = at("2026-02-03T14:59:59Z");
    assert_eq!(unpriced.positions.len(), 2);
    assert_eq!(unpriced.total, None);
    assert_eq!(unpriced.positions[0].price, None);
    let first = at("2026-02-03T15:00:00Z");
    assert_eq!(first.total.unwrap().to_string(), "50099");
    let later = at("2026-02-06T18:00:00+03:00");
    assert_eq!(later.positions[0].value.unwrap().to_string(), "32525");
    assert_eq!(later.total.unwrap().to_string(), "53554");
    let missing = at("2026-02-08T10:00:00+03:00");
    assert_eq!(
        missing.positions[2].quantity.to_string(),
        "0.123456789012345678"
    );
    assert_eq!(missing.positions[2].value, None);
    assert_eq!(missing.total, None);
}
