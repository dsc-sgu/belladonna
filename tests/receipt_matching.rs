use belladonna::finance::{Mcc, Period, Store};
use serde_json::{Value, json};
use std::fs;

fn fixture(rows: &[(&str, &str)]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.init().unwrap();
    let archive: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, (local, address))| {
            json!({
                "fiscalDriveNumber":"001", "fiscalDocumentNumber":i+1,"fiscalSign":"003",
                "dateTime":local,"totalSum":150.50,"operationType":1,"retailPlaceAddress":address,
                "items":[{"name":"Чай","sum":150.50,"quantity":1,"price":150.50}]
            })
        })
        .collect();
    fs::write(
        dir.path().join("raw/fns/list.json"),
        serde_json::to_vec(&archive).unwrap(),
    )
    .unwrap();
    (dir, store)
}

fn purchases(times: &[&str]) -> belladonna::finance::Portfolio {
    let operations: Vec<Value> = times
        .iter()
        .enumerate()
        .map(|(i, time)| {
            json!({
                "id": i.to_string(), "kind":"purchase", "occurred_at":time, "mcc":"5812",
                "movements":[{"account_id":"card","asset_id":"RUB","quantity":"-150.50"}]
            })
        })
        .collect();
    serde_json::from_value(json!({
        "accounts":[{"id":"card","kind":"bank"}],
        "assets":[{"id":"RUB","kind":"currency"}],
        "operations":operations
    }))
    .unwrap()
}

#[test]
fn register_and_bank_use_different_calendar_days_but_match_in_utc() {
    let (_dir, store) = fixture(&[
        (
            "2026-09-02T00:01:00",
            "410000, Саратовская обл., г.Саратов, ул. Московская",
        ),
        ("2026-09-02T10:58:00", "Республика Татарстан, г. Казань"),
        ("2026-09-02T17:03:00", "г. Москва"),
    ]);
    let r = store
        .rebuild_with(purchases(&[
            "2026-09-01T22:59:30+03:00",
            "2026-09-02T08:00:00Z",
            "2026-09-02T17:00:59+03:00",
        ]))
        .unwrap();
    assert_eq!((r.total_receipts, r.receipts), (3, 3));
    let first = "2026-09-01".parse().unwrap();
    let rows = store
        .purchases_by_mcc(
            Period::new(first, "2026-09-02".parse().unwrap()).unwrap(),
            Some(&Mcc::from("5812")),
        )
        .unwrap();
    assert_eq!(rows[0].receipts[0].receipt_id.as_str(), "001:1:003");
    assert_eq!(
        rows.iter()
            .map(|r| r.receipts[0].delta_seconds)
            .collect::<Vec<_>>(),
        [90, -120, 121]
    );
    assert_eq!(
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT time_zone FROM receipts WHERE id='001:1:003'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "Europe/Saratov"
    );
}

#[test]
fn closest_purchase_uses_the_register_zone_and_ignores_unknown_or_conflicting_zones() {
    let (_dir, store) = fixture(&[
        ("2026-09-02T13:00:00", "Саратовская область, г Саратов"),
        ("2026-09-02T13:00:00", "ул. Московская, 1"),
        ("2026-09-02T13:00:00", "г. Саратов, г. Москва"),
    ]);
    let r = store
        .rebuild_with(purchases(&[
            "2026-09-02T13:00:00+03:00",
            "2026-09-02T12:04:39+03:00",
        ]))
        .unwrap();
    assert_eq!((r.total_receipts, r.receipts), (3, 1));
    assert_eq!(linked_deltas(&store), [-279]);
}

fn linked_deltas(store: &Store) -> Vec<i64> {
    let db = store.connection().unwrap();
    let mut query = db
        .prepare(
            "SELECT delta_seconds FROM purchase_receipts JOIN purchase_debits USING (operation_id)
         ORDER BY occurred_at, delta_seconds",
        )
        .unwrap();
    query
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn only_mutual_nearest_neighbors_match_without_reassigning_leftovers() {
    let (_dir, store) = fixture(&[
        ("2026-09-02T12:00:00", "г. Москва"),
        ("2026-09-02T12:00:30", "г. Москва"),
    ]);
    // Оба чека ближе к 12:00:20. Второе списание не получает оставшийся чек.
    for times in [
        ["2026-09-02T12:00:20+03:00", "2026-09-02T13:00:00+03:00"],
        ["2026-09-02T13:00:00+03:00", "2026-09-02T12:00:20+03:00"],
    ] {
        store.rebuild_with(purchases(&times)).unwrap();
        assert_eq!(linked_deltas(&store), [10]);
    }
}

#[test]
fn equal_distances_on_either_side_prevent_matching() {
    let (_dir, store) = fixture(&[("2026-09-02T12:00:00", "г. Москва")]);
    let report = store
        .rebuild_with(purchases(&[
            "2026-09-02T11:59:00+03:00",
            "2026-09-02T12:01:00+03:00",
        ]))
        .unwrap();
    assert_eq!(report.receipts, 0);

    let (_dir, store) = fixture(&[
        ("2026-09-02T11:59:00", "г. Москва"),
        ("2026-09-02T12:01:00", "г. Москва"),
    ]);
    let report = store
        .rebuild_with(purchases(&["2026-09-02T12:00:00+03:00"]))
        .unwrap();
    assert_eq!(report.receipts, 0);
}

#[test]
fn duplicate_nearest_instant_does_not_fall_back_to_a_more_distant_purchase() {
    let (_dir, store) = fixture(&[("2026-09-02T12:00:00", "г. Москва")]);
    let report = store
        .rebuild_with(purchases(&[
            "2026-09-02T12:00:00+03:00",
            "2026-09-02T09:00:00Z",
            "2026-09-02T12:05:00+03:00",
        ]))
        .unwrap();
    assert_eq!(report.receipts, 0);
}

#[test]
fn time_window_includes_exactly_24_hours_in_both_directions() {
    let (_dir, store) = fixture(&[("2026-09-02T12:00:00", "г. Москва")]);
    for (time, expected) in [
        ("2026-09-01T08:59:59.999Z", 0),
        ("2026-09-01T09:00:00Z", 1),
        ("2026-09-03T09:00:00Z", 1),
        ("2026-09-03T09:00:00.001Z", 0),
    ] {
        let report = store.rebuild_with(purchases(&[time])).unwrap();
        assert_eq!(report.receipts, expected, "{time}");
    }
}

#[test]
fn repeated_amounts_can_produce_two_independent_pairs() {
    let (_dir, store) = fixture(&[
        ("2026-09-02T08:00:00", "г. Москва"),
        ("2026-09-02T16:00:00", "г. Москва"),
    ]);
    store
        .rebuild_with(purchases(&[
            "2026-09-02T15:30:00+03:00",
            "2026-09-02T08:05:00+03:00",
        ]))
        .unwrap();
    assert_eq!(linked_deltas(&store), [-300, 1800]);
}

#[test]
fn standalone_receipts_survive_without_banking_data_and_do_not_create_movements() {
    let (dir, store) = fixture(&[("2026-09-01T19:00:00", "")]);
    let archive = json!([
        {"fiscalDriveNumber":"001","fiscalDocumentNumber":2,"fiscalSign":"003","dateTime":"2026-09-01T18:00:00","totalSum":50,"operationType":2,"items":[{"name":"Хлеб","sum":50,"price":50,"quantity":1}]},
        {"fiscalDriveNumber":"001","fiscalDocumentNumber":3,"fiscalSign":"003","dateTime":"2026-09-01T17:00:00","totalSum":90,"operationType":1,"items":[]}
    ]);
    fs::write(dir.path().join("raw/fns/more.json"), archive.to_string()).unwrap();
    store.rebuild().unwrap();
    fs::rename(dir.path().join("raw"), dir.path().join("archive")).unwrap();
    let r = store.report().unwrap();
    assert_eq!(
        (r.total_receipts, r.receipts, r.movements, r.operations),
        (3, 0, 0, 0)
    );
    assert!(r.by_class.is_empty());
    let count: i64 = store
        .connection()
        .unwrap()
        .query_row("SELECT count(*) FROM receipt_items", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 2);
}

fn document(number: u64, time: &str, inn: &str, amount: f64) -> Value {
    json!({
        "fiscalDriveNumber":"001", "fiscalDocumentNumber":number, "fiscalSign":"003",
        "dateTime":format!("2026-09-02T{time}"), "retailPlaceAddress":"г. Москва",
        "userInn":inn, "operationType":1, "totalSum":amount, "ecashTotalSum":amount,
        "items":[{"name":"Билет", "sum":amount, "quantity":1, "price":amount}]
    })
}

fn group_fixture(documents: &[Value]) -> (tempfile::TempDir, Store) {
    let (dir, store) = fixture(&[]);
    fs::write(
        dir.path().join("raw/fns/list.json"),
        serde_json::to_vec(documents).unwrap(),
    )
    .unwrap();
    (dir, store)
}

#[test]
fn two_groups_keep_individual_receipts_and_count_each_debit_once() {
    let ticket = document(1, "12:01:00", "1234567890", 70.0);
    let mut fee = document(3, "12:01:30", "1234567890", 10.5);
    fee["items"][0]["name"] = json!("Сбор");
    let (_dir, store) = group_fixture(&[
        document(5, "12:12:00", "1234567890", 100.0),
        fee,
        ticket.clone(),
        document(4, "12:10:00", "1234567890", 50.5),
        document(2, "12:01:00", "1234567890", 70.0),
        ticket,
    ]);
    let report = store
        .rebuild_with(purchases(&[
            "2026-09-02T12:07:00+03:00",
            "2026-09-02T09:00:00Z",
        ]))
        .unwrap();
    assert_eq!(
        (report.receipts, report.total_receipts, report.unreconciled),
        (5, 5, 0)
    );
    assert_eq!(report.movements, 2);
    let day = "2026-09-02".parse().unwrap();
    let period = Period::new(day, day).unwrap();
    let rows = store
        .purchases_by_mcc(period, Some(&Mcc::from("5812")))
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0]
            .receipts
            .iter()
            .map(|r| (r.receipt_id.as_str(), r.delta_seconds))
            .collect::<Vec<_>>(),
        [("001:1:003", 60), ("001:2:003", 60), ("001:3:003", 90)]
    );
    assert_eq!(rows[1].receipts.len(), 2);
    let mcc = store.by_mcc(period).unwrap();
    assert_eq!(mcc[0].purchases, 2);
    assert_eq!(mcc[0].spent, 301.into());
    assert_eq!(store.cashflow(period).unwrap()[0].expenses, mcc[0].spent);
    assert_eq!(report.by_class[0].spent, mcc[0].spent);
    let count: i64 = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM purchases WHERE source='receipt'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 5);
}

#[test]
fn groups_require_the_same_known_seller_exact_total_and_close_payment_times() {
    let a = document(1, "12:00:00", "1234567890", 100.0);
    let b = document(2, "12:00:30", "1234567890", 50.5);
    let mut cash = b.clone();
    cash["ecashTotalSum"] = json!(0);
    cash["cashTotalSum"] = json!(50.5);
    for other in [
        document(2, "12:00:30", "0987654321", 50.5),
        document(2, "12:00:30", "1234567890", 50.49),
        document(2, "12:02:01", "1234567890", 50.5),
        cash,
    ] {
        let (_dir, store) = group_fixture(&[a.clone(), other]);
        assert_eq!(
            store
                .rebuild_with(purchases(&["2026-09-02T12:00:00+03:00"]))
                .unwrap()
                .receipts,
            0
        );
    }
    let (_dir, store) = group_fixture(&[a, b]);
    assert_eq!(
        store
            .rebuild_with(purchases(&["2026-09-02T11:55:29+03:00"]))
            .unwrap()
            .receipts,
        0
    );
    let (_dir, store) = group_fixture(&[
        document(1, "12:00:00", " ", 100.0),
        document(2, "12:00:00", " ", 50.5),
    ]);
    assert_eq!(
        store
            .rebuild_with(purchases(&["2026-09-02T12:00:00+03:00"]))
            .unwrap()
            .receipts,
        0
    );
}

#[test]
fn groups_cannot_steal_a_single_match_or_break_ties_between_debits_or_sellers() {
    let a = document(1, "12:00:00", "1234567890", 100.0);
    let b = document(2, "12:00:00", "1234567890", 50.5);
    let at = "2026-09-02T12:00:00+03:00";
    let (_dir, store) = group_fixture(&[a.clone(), b.clone()]);
    assert_eq!(
        store
            .rebuild_with(purchases(&[at, "2026-09-02T12:01:00+03:00"]))
            .unwrap()
            .receipts,
        0
    );
    let (_dir, store) = group_fixture(&[
        a.clone(),
        b.clone(),
        document(3, "12:00:00", "0987654321", 120.0),
        document(4, "12:00:00", "0987654321", 30.5),
    ]);
    assert_eq!(store.rebuild_with(purchases(&[at])).unwrap().receipts, 0);
    let (_dir, store) = group_fixture(&[a, b, document(3, "12:01:00", "0987654321", 150.5)]);
    assert_eq!(store.rebuild_with(purchases(&[at])).unwrap().receipts, 1);
    assert_eq!(linked_deltas(&store), [60]);
}

#[test]
fn item_errors_cannot_cancel_across_receipts_of_one_purchase() {
    let mut a = document(1, "12:00:00", "1234567890", 100.0);
    let mut b = document(2, "12:00:00", "1234567890", 50.5);
    a["items"][0]["sum"] = json!(101);
    b["items"][0]["sum"] = json!(49.5);
    let (_dir, store) = group_fixture(&[a, b]);
    let report = store
        .rebuild_with(purchases(&["2026-09-02T12:00:00+03:00"]))
        .unwrap();
    assert_eq!((report.receipts, report.unreconciled), (2, 1));
    assert_eq!(report.by_class[0].spent, report.by_mcc[0].spent);
}

fn qr_fixture(documents: &[Value]) -> (tempfile::TempDir, Store) {
    let (dir, store) = group_fixture(documents);
    fs::write(
        dir.path().join("raw/ozon/statement.pdf"),
        include_bytes!("fixtures/parsers/ozon-extended.pdf"),
    )
    .unwrap();
    (dir, store)
}

fn qr_receipt(id: u64, time: &str) -> Value {
    let mut receipt = document(id, time, "1234567890", 100.0);
    receipt["dateTime"] = json!(format!("2026-03-02T{time}"));
    receipt["retailPlaceAddress"] = json!("г. Саратов");
    receipt
}

#[test]
fn ozon_qr_requires_a_unique_electronic_receipt_and_counts_the_debit_once() {
    // Списание в 13:00 МСК, на кассе в Саратове 14:00.
    let (dir, store) = qr_fixture(&[qr_receipt(1, "15:00:00")]);
    let day = "2026-03-02".parse().unwrap();
    let period = Period::new(day, day).unwrap();
    let report = store.rebuild().unwrap();
    assert_eq!((report.receipts, report.movements), (1, 4));
    assert_eq!(linked_deltas(&store), [3600]);
    let flow = store.cashflow(period).unwrap();
    assert_eq!(flow[0].purchases, 300.into());
    assert_eq!(flow[0].transfers_out, 0.into());
    fs::remove_file(dir.path().join("raw/fns/list.json")).unwrap();
    assert_eq!(store.rebuild().unwrap().receipts, 0);
    let flow = store.cashflow(period).unwrap();
    assert_eq!(flow[0].purchases, 200.into());
    assert_eq!(flow[0].transfers_out, 100.into());
}

#[test]
fn qr_without_a_clear_match_stays_a_transfer() {
    let mut unknown_payment = qr_receipt(1, "14:00:00");
    unknown_payment["ecashTotalSum"] = Value::Null;
    for receipts in [
        vec![qr_receipt(1, "15:00:01")],
        vec![unknown_payment],
        vec![qr_receipt(1, "14:00:00"), qr_receipt(2, "16:00:00")],
    ] {
        let (_dir, store) = qr_fixture(&receipts);
        assert_eq!(store.rebuild().unwrap().receipts, 0);
    }
}

#[test]
fn another_debit_of_the_same_amount_blocks_qr_and_plain_transfers_never_match() {
    let mut extra = purchases(&["2026-03-02T13:01:00+03:00"]);
    let op = &mut extra.operations[0];
    op.kind = belladonna::finance::OperationKind::Transfer;
    op.movements[0].quantity = (-100).into();
    let (dir, store) = qr_fixture(&[qr_receipt(1, "14:00:00")]);
    assert_eq!(store.rebuild_with(extra).unwrap().receipts, 0);
    fs::remove_file(dir.path().join("raw/ozon/statement.pdf")).unwrap();
    let mut transfer = purchases(&["2026-03-02T13:00:00+03:00"]);
    transfer.operations[0].kind = belladonna::finance::OperationKind::Transfer;
    transfer.operations[0].movements[0].quantity = (-100).into();
    assert_eq!(store.rebuild_with(transfer).unwrap().receipts, 0);
}
