use belladonna::finance::{Category, Decimal, Mcc, PurchaseClass, Store};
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

fn archive(number: u64, second: f64) -> String {
    json!([{"fiscalDriveNumber":"001", "fiscalDocumentNumber":number,"fiscalSign":"003",
        "dateTime":"2026-03-02T00:11:50","totalSum":250.50,
        "operationType":1,"retailPlaceAddress":"г. Москва","ecashTotalSum":250.50,"items":[
            {"name":"Чай","quantity":1,"price":100,"sum":100},
            {"name":"Пирог","quantity":1,"price":second,"sum":second}]}])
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
    assert_eq!(
        first.by_class[0].group,
        Some(PurchaseClass::from("Рестораны"))
    );
    assert_eq!(first.by_class[0].spent, Decimal::new(2505, 1));
    assert_eq!(first.by_category[0].group, Some(Category::from("Обеды")));
    fs::write(
        dir.path().join("rules.toml"),
        "[purchases]\n'Чай' = 'Напитки'\n'Пирог' = 'Еда'\n",
    )
    .unwrap();
    for path in ["raw/fns/a.json", "raw/fns/b.json"] {
        fs::write(dir.path().join(path), archive(1, 150.5)).unwrap();
    }
    store.rebuild().unwrap();
    let later = Store::new(dir.path()).report().unwrap();
    assert_eq!(later.receipts, 1);
    assert_eq!(later.total_receipts, 1);
    assert_eq!(later.by_mcc.len(), 1);
    assert_eq!(later.by_mcc[0].group, Some(Mcc::from("5812")));
    assert_eq!(later.by_mcc[0].spent, Decimal::new(2505, 1));
    assert_eq!(
        later
            .by_class
            .iter()
            .map(|t| (t.group.as_ref().map(PurchaseClass::as_str), t.spent))
            .collect::<Vec<_>>(),
        [
            (Some("Еда"), Decimal::new(1505, 1)),
            (Some("Напитки"), Decimal::from(100))
        ]
    );
    let offset: i32 = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT offset_seconds FROM movements JOIN purchase_receipts USING (operation_id)",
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
    fs::write(dir.path().join("raw/fns/a.json"), archive(1, 170.0)).unwrap();
    let mismatch = store.rebuild().unwrap();
    assert_eq!(mismatch.unreconciled, 1);
    #[cfg(feature = "products")]
    {
        let day = "2026-03-02".parse().unwrap();
        let period = belladonna::finance::Period::new(day, day).unwrap();
        assert!(store.by_product(period).unwrap().is_empty());
    }
    assert_eq!(mismatch.by_class[0].spent, Decimal::new(2505, 1));
    fs::write(dir.path().join("raw/fns/b.json"), archive(2, 150.5)).unwrap();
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
            .map(|t| (t.currency.as_str(), t.spent))
            .collect::<Vec<_>>(),
        [
            ("RUB", Decimal::new(2505, 1)),
            ("USD", Decimal::new(2505, 1))
        ]
    );
}

#[test]
fn one_receipt_cannot_cover_two_accounts_or_a_partial_card_payment() {
    let (dir, store) = fixture();
    let receipt = dir.path().join("raw/fns/a.json");
    fs::write(&receipt, archive(1, 150.5)).unwrap();
    let second_account = dir.path().join("raw/tbank/second.ofx");
    fs::write(&second_account, OFX.replace("test-", "second-")).unwrap();
    let ambiguous = store.rebuild().unwrap();
    assert_eq!(ambiguous.receipts, 0);
    assert_eq!(ambiguous.by_class[0].spent, Decimal::from(501));
    fs::remove_file(second_account).unwrap();
    let mut partial: serde_json::Value = serde_json::from_str(&archive(1, 150.5)).unwrap();
    partial[0]["ecashTotalSum"] = json!(100);
    partial[0]["cashTotalSum"] = json!(150.50);
    fs::write(receipt, partial.to_string()).unwrap();
    let summary = store.rebuild().unwrap();
    assert_eq!((summary.total_receipts, summary.receipts), (1, 0));
    let payments: (i64, bool) = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(*), sum(amount) = 250.50 FROM receipt_settlements",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(payments, (2, true));
}

#[test]
fn fractional_purchase_never_rounds_to_the_amount_of_another_receipt() {
    let (dir, store) = fixture();
    fs::write(dir.path().join("raw/fns/a.json"), archive(1, 150.5)).unwrap();
    let extra = serde_json::from_value(json!({
        "accounts": [{"id":"cash", "kind":"cash"}],
        "operations": [{
            "id":"second", "kind":"purchase", "mcc":"5812",
            "occurred_at":"2026-03-02T00:11:12+03:00",
            "movements":[{"asset_id":"RUB", "account_id":"cash", "quantity":"-250.500000000000000001"}]
        }]
    })).unwrap();
    let report = store.rebuild_with(extra).unwrap();
    assert_eq!(report.receipts, 1);
    assert_eq!(report.by_mcc[0].spent.to_string(), "501.000000000000000001");
    let actual: String = store.connection().unwrap().query_row(
        "SELECT amount::VARCHAR FROM purchases WHERE operation_id = 'second' AND source = 'mcc_fallback'", [], |row| row.get(0)
    ).unwrap();
    assert_eq!(actual, "250.500000000000000001");
}

#[test]
fn old_snapshot_requires_reimport_instead_of_guessing_amount_units() {
    let (dir, store) = fixture();
    fs::write(dir.path().join("data/CURRENT"), "snapshot-old").unwrap();
    assert!(store.report().unwrap_err().to_string().contains("import"));
    assert_eq!(
        store.rebuild().unwrap().by_class[0].spent,
        Decimal::new(2505, 1)
    );
}

#[test]
fn identifiers_and_mcc_keep_leading_zeroes_across_formats() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.init().unwrap();
    fs::write(
        dir.path().join("rules.toml"),
        "[mcc]\n'0742' = 'Ветеринария'\n",
    )
    .unwrap();
    let portfolio = serde_json::from_value(json!({
        "accounts": [{"id":"001", "kind":"bank", "number":"000123"}],
        "assets": [{"id":"RUB", "kind":"currency"}],
        "operations": [{
            "id":"002", "kind":"purchase", "mcc":"0742", "bank_category":"Услуги",
            "occurred_at":"2026-03-02T00:11:12+03:00",
            "movements":[{"asset_id":"RUB", "account_id":"001", "quantity":"-25"}]
        }]
    }))
    .unwrap();
    store.rebuild_with(portfolio).unwrap();
    let report = store.report().unwrap();
    assert_eq!(report.by_mcc[0].group, Some(Mcc::from("0742")));
    assert_eq!(report.by_category[0].group, Some(Category::from("Услуги")));
    assert_eq!(
        report.by_class[0].group,
        Some(PurchaseClass::from("Ветеринария"))
    );
    assert_eq!(json!(report)["by_mcc"][0]["group"], "0742");
    let ids: (String, String, String) = store.connection().unwrap().query_row(
        "SELECT p.operation_id, a.id, a.number FROM purchases p JOIN accounts a ON p.account_id = a.id", [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).unwrap();
    assert_eq!(ids, ("002".into(), "001".into(), "000123".into()));
}

#[test]
fn explicit_salary_is_income_but_ordinary_top_ups_and_own_transfers_are_not() {
    let (dir, store) = fixture();
    let ofx = OFX.replace(
        "Кэшбэк</NAME><MEMO>Бонусы",
        "Выплата</NAME><MEMO>Пополнения",
    );
    fs::write(dir.path().join("raw/tbank/bank.ofx"), ofx).unwrap();
    for (category, user, description, include, expected) in [
        ("Пополнения", "Зарплата", "Зачисление", "Да", "income"),
        ("Пополнения", "", "Зачисление", "Да", "transfer"),
        ("Пополнения", "Зарплата", "Зачисление", "Нет", "transfer"),
        (
            "Переводы",
            "Зарплата",
            "Перевод между своими счетами",
            "Да",
            "transfer",
        ),
    ] {
        fs::write(dir.path().join("raw/tbank/card.csv"), format!(
            "Имя счёта;Статус;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория по-умолчанию;Ваша категория;Описание;Учёт в аналитике\nОсновной;Ок;11.03.2026 12:13:14;10,00;RUB;{category};{user};{description};{include}\n"
        )).unwrap();
        store.rebuild().unwrap();
        let actual: String = store
            .connection()
            .unwrap()
            .query_row("SELECT kind FROM movements WHERE quantity > 0", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(actual, expected);
    }
}
