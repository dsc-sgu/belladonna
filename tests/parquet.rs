use belladonna::finance::Store;
use serde_json::json;
use std::fs;

const OFX: &str = include_str!("../crates/tbank/tests/fixtures/operations.ofx");
const CSV: &str = "Имя счёта;Статус;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория по-умолчанию;Ваша категория;MCC\nОсновной;Ок;02.03.2026 00:11:12;-250,50;RUB;Кафе;Обеды;5812\n";

fn fixture() -> (tempfile::TempDir, Store) {
    let dir = tempfile::Builder::new()
        .prefix("чек ' 1")
        .tempdir()
        .unwrap();
    let store = Store::new(dir.path());
    store.init().unwrap();
    fs::write(dir.path().join("raw/tbank/bank.ofx"), OFX).unwrap();
    fs::write(dir.path().join("raw/tbank/card.csv"), CSV).unwrap();
    (dir, store)
}

fn archive(key: &str, second: i64) -> String {
    json!({"version":1,"receipts":{(key):{"createdDate":"2026-03-02T00:11:50","totalSum":"250.50"}},
        "fiscalData":{(key):{"operationType":1,"ecashTotalSum":"250.50","items":[
            {"name":"Чай","sum":10000},{"name":"Пирог","sum":second}]}}})
    .to_string()
}

#[test]
fn late_receipt_replaces_the_mcc_fallback_without_changing_spending() {
    let (dir, store) = fixture();
    fs::write(dir.path().join("raw/tbank/duplicate.OFX"), OFX).unwrap();
    let first = store.rebuild().unwrap();
    assert_eq!(&fs::read(store.path()).unwrap()[..4], b"PAR1");
    assert_eq!(first.movements, 2);
    assert_eq!(first.receipts, 0);
    assert_eq!(first.by_class[0].group.as_deref(), Some("Рестораны"));
    assert_eq!(first.by_class[0].spent_minor, 25050);
    assert_eq!(first.by_category[0].group.as_deref(), Some("Обеды"));
    fs::write(
        dir.path().join("rules.toml"),
        "[purchases]\n'Чай' = 'Напитки'\n'Пирог' = 'Еда'\n",
    )
    .unwrap();
    for path in ["raw/fns/a.json", "raw/fns/b.json"] {
        fs::write(dir.path().join(path), archive("a", 15050)).unwrap();
    }
    store.rebuild().unwrap();
    let later = Store::new(dir.path()).report().unwrap();
    assert_eq!(later.receipts, 1);
    assert_eq!(later.by_mcc.len(), 1);
    assert_eq!(later.by_mcc[0].group.as_deref(), Some("5812"));
    assert_eq!(later.by_mcc[0].spent_minor, 25050);
    assert_eq!(
        later
            .by_class
            .iter()
            .map(|t| (t.group.as_deref(), t.spent_minor))
            .collect::<Vec<_>>(),
        [(Some("Еда"), 15050), (Some("Напитки"), 10000)]
    );
    let offset: i32 = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT offset_seconds FROM movements WHERE receipt IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(offset, 10800);
}

#[test]
fn conflicts_and_broken_inputs_keep_the_previous_snapshot() {
    let (dir, store) = fixture();
    store.rebuild().unwrap();
    let original = fs::read(store.path()).unwrap();
    let bank = dir.path().join("raw/tbank/bank.ofx");
    let duplicate = dir.path().join("raw/tbank/duplicate.ofx");
    fs::write(&duplicate, OFX.replace("-250.5000", "-125.50")).unwrap();
    assert!(store.rebuild().is_err());
    fs::remove_file(duplicate).unwrap();
    fs::remove_file(bank).unwrap();
    assert!(store.rebuild().is_err());
    assert_eq!(fs::read(store.path()).unwrap(), original);
}

#[test]
fn mismatched_items_never_inflate_the_debit_and_ambiguous_receipts_are_not_attached() {
    let (dir, store) = fixture();
    fs::write(dir.path().join("raw/fns/a.json"), archive("a", 17000)).unwrap();
    let mismatch = store.rebuild().unwrap();
    assert_eq!(mismatch.unreconciled, 1);
    assert_eq!(mismatch.by_class[0].spent_minor, 25050);
    fs::write(dir.path().join("raw/fns/b.json"), archive("b", 15050)).unwrap();
    let ambiguous = store.rebuild().unwrap();
    assert_eq!(ambiguous.receipts, 0);
    assert_eq!(ambiguous.by_class.len(), 1);
}

#[test]
fn ofx_only_excludes_transfers_and_separates_currencies() {
    let (dir, store) = fixture();
    let bank = dir.path().join("raw/tbank");
    fs::remove_file(bank.join("card.csv")).unwrap();
    fs::write(
        bank.join("usd.ofx"),
        OFX.replace("test-", "usd-").replace("RUB", "USD"),
    )
    .unwrap();
    fs::write(
        bank.join("transfers.ofx"),
        OFX.replace("test-", "other-")
            .replace("Рестораны", "Переводы"),
    )
    .unwrap();
    let report = store.rebuild().unwrap();
    assert_eq!(report.movements, 6);
    assert_eq!(
        report
            .by_class
            .iter()
            .map(|t| (t.currency.as_str(), t.spent_minor))
            .collect::<Vec<_>>(),
        [("RUB", 25050), ("USD", 25050)]
    );
}

#[test]
fn one_receipt_cannot_cover_two_accounts_or_a_partial_card_payment() {
    let (dir, store) = fixture();
    let receipt = dir.path().join("raw/fns/a.json");
    fs::write(&receipt, archive("a", 15050)).unwrap();
    let second_account = dir.path().join("raw/tbank/second.ofx");
    fs::write(&second_account, OFX.replace("test-", "second-")).unwrap();
    let ambiguous = store.rebuild().unwrap();
    assert_eq!(ambiguous.receipts, 0);
    assert_eq!(ambiguous.by_class[0].spent_minor, 50100);
    fs::remove_file(second_account).unwrap();
    let mut partial: serde_json::Value = serde_json::from_str(&archive("a", 15050)).unwrap();
    partial["fiscalData"]["a"]["ecashTotalSum"] = json!("100.00");
    fs::write(receipt, partial.to_string()).unwrap();
    assert_eq!(store.rebuild().unwrap().receipts, 0);
}
