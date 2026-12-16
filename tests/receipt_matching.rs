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
    assert_eq!(rows[0].receipt_id.as_ref().unwrap().as_str(), "001:1:003");
    assert_eq!(
        rows.iter()
            .map(|r| r.receipt_delta_seconds)
            .collect::<Vec<_>>(),
        [Some(90), Some(-120), Some(121)]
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
            "SELECT receipt_delta_seconds FROM purchase_debits
         WHERE receipt_id IS NOT NULL ORDER BY occurred_at",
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
