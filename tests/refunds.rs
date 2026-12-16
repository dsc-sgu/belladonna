use belladonna::finance::{Decimal, Period, Store};
use serde_json::{Value, json};
use std::fs;

fn sale() -> Value {
    json!({
        "fiscalDriveNumber":"001", "fiscalDocumentNumber":1, "fiscalSign":"003",
        "dateTime":"2026-03-02T00:12:00", "retailPlaceAddress":"г. Москва",
        "userInn":"1234567890", "operationType":1, "totalSum":250.50, "ecashTotalSum":250.50,
        "items":[{"name":"Чай", "sum":200,"quantity":2,"price":100,"paymentType":4},
                 {"name":"Мёд", "sum":50.50,"quantity":1,"price":50.50,"paymentType":4}]
    })
}

fn refund() -> Value {
    let mut r = sale();
    r["fiscalDocumentNumber"] = json!(2);
    r["operationType"] = json!(2);
    r["dateTime"] = json!("2026-03-11T00:00:40");
    r["items"].as_array_mut().unwrap().reverse();
    r
}

fn statement() -> String {
    let ofx = include_str!("../crates/tbank/tests/fixtures/operations.ofx");
    let (first, _) = ofx.split_once("<STMTTRNRS><STMTRS>").unwrap();
    format!("{first}</BANKMSGSRSV1></OFX>")
        .replace("<TRNAMT>0</TRNAMT>", "<TRNAMT>250.50</TRNAMT>")
        .replace("Зачисление кэшбэка", "Кафе")
        .replace("Бонусы", "Рестораны")
}

fn fixture(docs: &[Value], bank: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.init().unwrap();
    if !bank.is_empty() {
        fs::write(dir.path().join("raw/tbank/card.ofx"), bank).unwrap();
    }
    fs::write(
        dir.path().join("raw/fns/docs.json"),
        serde_json::to_vec(docs).unwrap(),
    )
    .unwrap();
    store.rebuild().unwrap();
    (dir, store)
}

fn day(s: &str) -> Period {
    let date = s.parse().unwrap();
    Period::new(date, date).unwrap()
}

#[test]
fn refund_reduces_expenses_on_the_credit_date_without_changing_the_purchase() {
    let (_dir, store) = fixture(&[refund(), sale()], &statement());
    let report = store.report().unwrap();
    assert_eq!(
        (report.receipts, report.operations, report.unreconciled),
        (2, 2, 0)
    );
    let amount = Decimal::new(25050, 2);
    let purchase_day = day("2026-03-02");
    let purchases = store.purchases_by_mcc(purchase_day, None).unwrap();
    assert_eq!(purchases.len(), 1);
    assert_eq!(purchases[0].receipts.len(), 1);
    let link = &purchases[0].receipts[0];
    assert_eq!(
        link.refund_receipt_id.as_ref().unwrap().as_str(),
        "001:2:003"
    );
    assert!(
        link.refund_operation_id
            .as_ref()
            .unwrap()
            .as_str()
            .ends_with(":points")
    );
    assert_eq!(store.cashflow(purchase_day).unwrap()[0].expenses, amount);
    let flow = &store.cashflow(day("2026-03-11")).unwrap()[0];
    assert_eq!(
        (flow.income, flow.refunds, flow.expenses, flow.savings),
        (Decimal::ZERO, amount, -amount, amount)
    );
}

fn counts(store: &Store) -> (i64, i64) {
    store
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(refund_of_id), count(operation_id) FROM receipts WHERE operation_type=2",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn full_return_can_be_identified_without_any_statement() {
    let (_dir, store) = fixture(&[sale(), refund()], "");
    assert_eq!(counts(&store), (1, 0));
    assert_eq!(store.report().unwrap().operations, 0);
}

#[test]
fn refund_after_prepayment_points_only_to_the_final_receipt() {
    let mut paid = sale();
    let mut settled = sale();
    settled["fiscalDocumentNumber"] = json!(3);
    settled["dateTime"] = json!("2026-03-05T12:00:00");
    for item in paid["items"].as_array_mut().unwrap() {
        item["paymentType"] = json!(1);
    }
    let mut returned = refund();
    for doc in [&mut settled, &mut returned] {
        doc["ecashTotalSum"] = json!(0);
        doc["prepaidSum"] = json!(250.50);
    }
    let (_dir, store) = fixture(&[paid, settled, returned], &statement());
    assert_eq!(counts(&store), (1, 1));
    let purchases = store.purchases_by_mcc(day("2026-03-02"), None).unwrap();
    let links = &purchases[0].receipts;
    assert_eq!(links.len(), 2);
    assert!(links[0].refund_receipt_id.is_none());
    assert!(links[1].refund_operation_id.is_some());
    assert_eq!(store.report().unwrap().unreconciled, 0);
}

#[test]
fn ambiguous_reversed_partial_and_incompatible_documents_stay_unlinked() {
    let mut other_sale = sale();
    other_sale["fiscalDocumentNumber"] = json!(3);
    let mut other_return = refund();
    other_return["fiscalDocumentNumber"] = json!(4);
    let mut cases = vec![
        vec![sale(), other_sale, refund()],
        vec![sale(), refund(), other_return],
    ];
    for (key, value) in [
        ("/userInn", json!("9876543210")),
        ("/dateTime", json!("2026-03-01T00:00:00")),
        ("/items/0/name", json!("Кофе")),
        ("/items/0/quantity", json!(2)),
        ("/items/0/sum", json!(49)),
    ] {
        let mut r = refund();
        *r.pointer_mut(key).unwrap() = value;
        cases.push(vec![sale(), r]);
    }
    let mut partial = refund();
    partial["items"].as_array_mut().unwrap().pop();
    partial["ecashTotalSum"] = json!(50.50);
    partial["totalSum"] = json!(50.50);
    cases.push(vec![sale(), partial]);
    for docs in cases {
        let (_dir, store) = fixture(&docs, &statement());
        assert_eq!(counts(&store), (0, 0));
    }
}

#[test]
fn ambiguous_late_or_categorized_credits_are_not_reclassified() {
    let extra = "<STMTTRN><TRNTYPE>CREDIT</TRNTYPE><DTPOSTED>20260311023000.000[+3:MSK]</DTPOSTED>
        <TRNAMT>250.50</TRNAMT><FITID>second</FITID><NAME>Кафе</NAME><MEMO>Рестораны</MEMO></STMTTRN>";
    for bank in [
        statement().replace("</BANKTRANLIST>", &format!("{extra}</BANKTRANLIST>")),
        statement().replace("20260311000000", "20260311000541"),
        statement().replace("Кафе</NAME><MEMO>Рестораны", "Кэшбэк</NAME><MEMO>Бонусы"),
        statement().replace("Кафе</NAME><MEMO>Рестораны", "Перевод</NAME><MEMO>Переводы"),
    ] {
        let (_dir, store) = fixture(&[refund(), sale()], &bank);
        assert_eq!(counts(&store), (1, 0));
        assert_eq!(
            store.cashflow(day("2026-03-11")).unwrap()[0].refunds,
            Decimal::ZERO
        );
    }
}

#[test]
fn cash_return_does_not_explain_an_unrelated_credit() {
    let mut r = refund();
    r["ecashTotalSum"] = json!(0);
    r["cashTotalSum"] = json!(250.50);
    let (_dir, store) = fixture(&[r, sale()], &statement());
    assert_eq!(counts(&store), (1, 0));
}

#[test]
fn matching_debit_on_another_account_blocks_reclassification() {
    let (_dir, store) = fixture(&[sale(), refund()], &statement());
    let transfer = json!({
        "accounts":[{"id":"other","kind":"bank"}],
        "assets":[{"id":"RUB","kind":"currency"}],
        "operations":[{"kind":"transfer","id":"top-up","occurred_at":"2026-03-11T00:00:00+03:00",
            "movements":[{"account_id":"other","asset_id":"RUB","quantity":"-250.50"}]}]
    });
    store
        .rebuild_with(serde_json::from_value(transfer).unwrap())
        .unwrap();
    assert_eq!(counts(&store), (1, 0));
}

#[test]
fn an_explicit_refund_requires_the_original_account_and_currency() {
    let (_dir, store) = fixture(&[sale(), refund()], "");
    for (account, currency, expected) in
        [("other", "RUB", 0), ("card", "USD", 0), ("card", "RUB", 1)]
    {
        let data = json!({
            "accounts":[{"id":"card","kind":"bank"},{"id":"other","kind":"bank"}],
            "assets":[{"id":"RUB","kind":"currency"},{"id":"USD","kind":"currency"}],
            "operations":[
                {"kind":"purchase","id":"buy","occurred_at":"2026-03-02T00:12:00+03:00",
                 "movements":[{"account_id":"card","asset_id":"RUB","quantity":"-250.50"}]},
                {"kind":"refund","id":"return","occurred_at":"2026-03-11T06:00:00+03:00",
                 "movements":[{"account_id":account,"asset_id":currency,"quantity":"250.50"}]}
            ]
        });
        store
            .rebuild_with(serde_json::from_value(data).unwrap())
            .unwrap();
        assert_eq!(counts(&store), (1, expected));
    }
}
