use belladonna::finance::{Period, Store};
use serde_json::{Value, json};
use std::fs;

fn receipt(number: u64, time: &str, amount: u32, prepaid: bool) -> Value {
    let code = if prepaid { 1 } else { 4 };
    json!({
        "fiscalDriveNumber":"001", "fiscalDocumentNumber":number, "fiscalSign":"003",
        "dateTime":time, "retailPlaceAddress":"г. Москва", "retailPlace":"ozon.ru/",
        "userInn":"1234567890", "operationType":1, "totalSum":amount,
        "ecashTotalSum":if prepaid { amount } else { 0 },
        "prepaidSum":if prepaid { 0 } else { amount },
        "items":[{"name":"Чай", "sum":amount, "quantity":1, "price":amount, "paymentType":code}]
    })
}

fn fixture(documents: &[Value], bank: bool) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.init().unwrap();
    if bank {
        fs::write(
            dir.path().join("raw/ozon/orders.pdf"),
            include_bytes!("fixtures/parsers/ozon-classic.pdf"),
        )
        .unwrap();
    }
    fs::write(
        dir.path().join("raw/fns/archive.json"),
        serde_json::to_vec(documents).unwrap(),
    )
    .unwrap();
    (dir, store)
}

fn counts(store: &Store) -> (i64, i64) {
    store
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(operation_id), count(prepayment_id) FROM receipts",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn final_items_replace_the_prepayment_but_keep_the_original_payment_date() {
    let mut paid = receipt(1, "2026-03-02T11:00:00", 150, true);
    let mut settled = receipt(2, "2026-04-01T11:00:00", 150, false);
    paid["items"] = json!([
        {"name":"Чай","paymentType":1,"sum":120,"quantity":1,"price":120},
        {"name":"Предоплата доставки","paymentType":1,"sum":30,"quantity":1,"price":30}
    ]);
    settled["items"] = json!([
        {"name":"Доставка","paymentType":4,"sum":30,"quantity":1,"price":30},
        {"name":"Чай","paymentType":4,"sum":120,"quantity":1,"price":120}
    ]);
    let (dir, store) = fixture(&[settled.clone(), paid, settled], true);
    fs::write(
        dir.path().join("rules.toml"),
        "[purchases]\n'Доставка' = 'Услуги'\n",
    )
    .unwrap();
    let report = store.rebuild().unwrap();
    assert_eq!(
        (report.receipts, report.total_receipts, report.unreconciled),
        (2, 2, 0)
    );
    assert_eq!(counts(&store), (2, 1));
    let db = store.connection().unwrap();
    let detail: (i64, i64, i64) = db
        .query_row(
            "SELECT count(*),sum(amount)::BIGINT,
                sum(amount) FILTER (purchase_class='Услуги')::BIGINT
         FROM purchases WHERE source='receipt'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(detail, (2, 150, 30));
    let day = "2026-03-02".parse().unwrap();
    let purchases = store
        .purchases_by_mcc(Period::new(day, day).unwrap(), None)
        .unwrap();
    let links = &purchases.iter().find(|p| p.has_receipt).unwrap().receipts;
    assert_eq!(links.len(), 2);
    assert_eq!(links[1].prepayment_id.as_ref(), Some(&links[0].receipt_id));
}

#[test]
fn simultaneous_receipts_can_be_related_without_creating_a_bank_operation() {
    let paid = receipt(1, "2026-03-02T11:00:00", 150, true);
    let settled = receipt(2, "2026-03-02T11:00:00", 150, false);
    let (_dir, store) = fixture(&[paid, settled], false);
    let report = store.rebuild().unwrap();
    assert_eq!(counts(&store), (0, 1));
    assert_eq!(report.operations, 0);
    assert!(report.by_class.is_empty());
}

#[test]
fn ambiguous_incompatible_and_reversed_settlements_stay_unlinked() {
    let paid = receipt(1, "2026-03-02T11:00:00", 150, true);
    let settled = receipt(2, "2026-03-03T11:00:00", 150, false);
    let mut cases = vec![
        vec![
            paid.clone(),
            settled.clone(),
            receipt(3, "2026-03-04T11:00:00", 150, false),
        ],
        vec![
            paid.clone(),
            settled.clone(),
            receipt(3, "2026-03-01T11:00:00", 150, true),
        ],
        vec![paid.clone(), receipt(2, "2026-03-02T10:59:59", 150, false)],
        vec![paid.clone(), receipt(2, "2026-04-01T11:00:01", 150, false)],
    ];
    for (key, value) in [
        ("userInn", json!("9876543210")),
        ("operationType", json!(2)),
        ("prepaidSum", json!(149)),
        ("cashTotalSum", json!(1)),
        ("ecashTotalSum", json!(1)),
    ] {
        let mut other = settled.clone();
        other[key] = value;
        cases.push(vec![paid.clone(), other]);
    }
    let mut different = settled;
    different["items"][0]["name"] = json!("Кофе");
    cases.push(vec![paid, different]);
    for documents in cases {
        let (_dir, store) = fixture(&documents, false);
        store.rebuild().unwrap();
        assert_eq!(counts(&store), (0, 0));
    }
}

#[test]
fn ozon_order_paid_at_pickup_matches_once_in_either_pdf_form() {
    for name in ["ozon-classic.pdf", "ozon-extended.pdf"] {
        let settled = receipt(1, "2026-03-02T11:05:00", 150, false);
        let (dir, store) = fixture(&[settled], false);
        fs::copy(
            format!("tests/fixtures/parsers/{name}"),
            dir.path().join("raw/ozon/order.pdf"),
        )
        .unwrap();
        let report = store.rebuild().unwrap();
        assert_eq!((report.receipts, report.unreconciled), (1, 0));
        assert_eq!(counts(&store), (1, 0));
        let delta: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT delta_seconds FROM purchase_receipts", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(delta, 300);
    }
}

#[test]
fn pickup_rejects_wrong_shop_timing_duplicates_and_ordinary_card_debits() {
    let settled = receipt(1, "2026-03-02T11:01:00", 150, false);
    let mut wrong_shop = settled.clone();
    wrong_shop["retailPlace"] = json!("other-ozon.ru");
    let mut bad_detail = settled.clone();
    bad_detail["items"][0]["sum"] = json!(149);
    for documents in [
        vec![wrong_shop],
        vec![bad_detail],
        vec![settled, receipt(2, "2026-03-02T11:02:00", 150, false)],
        vec![receipt(1, "2026-03-03T11:00:01", 150, false)],
        vec![receipt(1, "2026-03-02T10:59:59", 150, false)],
        vec![receipt(1, "2026-03-02T10:12:00", 10, false)],
    ] {
        let (_dir, store) = fixture(&documents, true);
        assert_eq!(store.rebuild().unwrap().receipts, 0);
    }
}

#[test]
fn pickup_cannot_reuse_a_debit_with_a_regular_receipt() {
    let mut regular = receipt(1, "2026-03-02T11:00:00", 150, true);
    regular["items"][0]["paymentType"] = json!(4);
    let settled = receipt(2, "2026-03-02T11:01:00", 150, false);
    let (_dir, store) = fixture(&[regular, settled], true);
    let report = store.rebuild().unwrap();
    assert_eq!((report.receipts, report.unreconciled), (1, 0));
    assert_eq!(counts(&store), (1, 0));
}

fn import_card(dir: &tempfile::TempDir) {
    let ofx = include_str!("../crates/tbank/tests/fixtures/operations.ofx")
        .replace("Кафе &amp; чай", "Синяя лавка")
        .replace("-250.5000", "-250.0000");
    fs::write(dir.path().join("raw/tbank/card.ofx"), ofx).unwrap();
}

#[test]
fn unitemized_advance_and_final_receipt_share_one_purchase_without_losing_real_repetitions() {
    let mut payment = receipt(1, "2026-03-02T00:12:00", 250, true);
    payment["retailPlace"] = json!("Интернет-магазин");
    payment["items"][0]["paymentType"] = json!(3);
    payment["items"][0]["name"] = json!("Аванс");
    let mut final_receipt = receipt(2, "2026-03-09T12:00:00", 250, false);
    final_receipt["retailPlace"] = json!("Пункт выдачи");
    let item = json!({"name":"Книга","paymentType":4,"sum":125,"quantity":1,"price":125});
    final_receipt["items"] = json!([item, item]);
    let (dir, store) = fixture(&[payment], false);
    import_card(&dir);
    assert_eq!(store.rebuild().unwrap().receipts, 1);
    fs::write(
        dir.path().join("raw/fns/late.json"),
        json!([final_receipt]).to_string(),
    )
    .unwrap();
    let report = store.rebuild().unwrap();
    assert_eq!((report.receipts, report.unreconciled), (2, 0));
    let db = store.connection().unwrap();
    let links: (i64, i64) = db
        .query_row(
            "SELECT count(*),count(DISTINCT operation_id) FROM purchase_receipts",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(links, (2, 1));
    let items: (i64, i64, i64) = db
        .query_row(
            "SELECT count(*),count(*) FILTER (title='Книга'),sum(amount)::BIGINT FROM purchases",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(items, (2, 2, 250));
    let original: i64 = db
        .query_row(
            "SELECT count(*) FROM receipt_items WHERE title='Аванс'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(original, 1);
}

#[test]
fn full_settlement_without_prepayment_uses_the_same_rule_for_another_bank() {
    for (name, expected) in [("СИНЯЯ ЛАВКА", 1), ("Другая лавка", 0)] {
        let mut doc = receipt(1, "2026-03-02T08:00:00", 250, false);
        doc["retailPlace"] = json!(name);
        let (dir, store) = fixture(&[doc], false);
        import_card(&dir);
        assert_eq!(store.rebuild().unwrap().receipts, expected);
    }
}

#[cfg(feature = "products")]
#[test]
fn product_groups_use_final_lines_once_on_the_local_payment_date() {
    use belladonna::finance::{Decimal, ProductGroup, ProductKey};

    let mut advance = receipt(1, "2026-03-02T00:12:00", 250, true);
    advance["items"][0]["paymentType"] = json!(3);
    advance["items"][0]["name"] = json!("Аванс");
    let mut settled = receipt(2, "2026-03-09T12:00:00", 250, false);
    let cream =
        json!({"name":"Сметана 20% 200г", "sum":60, "quantity":1, "price":60, "paymentType":4});
    settled["items"] = json!([
        cream, cream,
        {"name":"СМЕТ.ПРОСТОКВ.15% 300Г", "sum":80.50, "quantity":1, "price":80.50, "paymentType":4},
        {"name":"Доставка", "sum":30, "quantity":1, "price":30, "paymentType":4},
        {"name":"Гель для стирки", "sum":19.50, "quantity":1, "price":19.50, "paymentType":4}
    ]);
    let (dir, store) = fixture(&[advance, settled], false);
    import_card(&dir);
    store.rebuild().unwrap();
    let day = |s: &str| {
        let d = s.parse().unwrap();
        Period::new(d, d).unwrap()
    };
    let rows = store.by_product(day("2026-03-02")).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].group,
        ProductGroup::Matched(ProductKey {
            dictionary: "сметана",
            retrieval: "сметана"
        })
    );
    assert_eq!(rows[0].currency.as_str(), "RUB");
    assert_eq!((rows[0].lines, rows[0].spent), (3, Decimal::new(2005, 1)));
    assert_eq!(
        rows[1].group,
        ProductGroup::Unrecognized(Some("Доставка".into()))
    );
    assert_eq!(
        rows[2].group,
        ProductGroup::Unrecognized(Some("Гель для стирки".into()))
    );
    assert_eq!(
        rows.iter().map(|r| r.spent).sum::<Decimal>(),
        Decimal::from(250)
    );
    assert!(store.by_product(day("2026-03-09")).unwrap().is_empty());
}
