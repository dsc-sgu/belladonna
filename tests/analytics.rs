use belladonna::finance::{Decimal, Mcc, Period, Store};
use serde_json::{Value, json};

fn op(id: &str, kind: &str, amount: &str) -> Value {
    json!({"id":id, "kind":kind, "occurred_at":"2026-03-02T12:00:00Z",
        "movements":[{"account_id":"bank","asset_id":"RUB","quantity":amount}]})
}

fn fixture(operations: &[Value]) -> (tempfile::TempDir, Store, Period) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let data = json!({
        "accounts":[{"id":"bank","kind":"bank"}],
        "assets":[{"id":"RUB","kind":"currency"},{"id":"USD","kind":"currency"}],
        "operations":operations,
    });
    store
        .rebuild_with(serde_json::from_value(data).unwrap())
        .unwrap();
    let day = "2026-03-02".parse().unwrap();
    (dir, store, Period::new(day, day).unwrap())
}

#[test]
fn mcc_drilldown_uses_local_midnights_and_never_combines_currencies() {
    let purchase = |id, at, amount, code: Option<&str>, currency| {
        let mut row = op(id, "purchase", amount);
        row["occurred_at"] = json!(at);
        row["mcc"] = json!(code);
        row["movements"][0]["asset_id"] = json!(currency);
        row
    };
    let code = Some("0742");
    let (_dir, store, day) = fixture(&[
        purchase(
            "end",
            "2026-03-02T23:59:59.999999-04:00",
            "-20.11",
            code,
            "RUB",
        ),
        purchase("start", "2026-03-02T00:00:00+05:00", "-9.89", code, "RUB"),
        purchase("early", "2026-03-01T23:59:59-04:00", "-300", code, "RUB"),
        purchase("late", "2026-03-03T00:00:00+05:00", "-100", code, "RUB"),
        purchase("other", "2026-03-02T12:00:00Z", "-10", None, "RUB"),
        purchase("usd", "2026-03-02T12:00:00Z", "-50", Some("5411"), "USD"),
    ]);
    let groups = store.by_mcc(day).unwrap();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].mcc, Some(Mcc::from("0742")));
    assert_eq!(groups[0].purchases, 2);
    assert_eq!(groups[0].spent, Decimal::from(30));
    assert_eq!(groups[0].share_percent, Decimal::from(75));
    assert_eq!(groups[1].mcc, None);
    assert_eq!(groups[2].currency.as_str(), "USD");
    assert_eq!(groups[2].share_percent, Decimal::ONE_HUNDRED);
    for group in groups {
        let rows = store.purchases_by_mcc(day, group.mcc.as_ref()).unwrap();
        assert_eq!(rows.iter().map(|p| p.amount).sum::<Decimal>(), group.spent);
        if rows.len() == 2 {
            assert_eq!(rows[0].id.as_str(), "start");
            assert_eq!(
                rows[0].occurred_at.to_rfc3339(),
                "2026-03-02T00:00:00+05:00"
            );
            assert_eq!(
                rows[1].occurred_at.to_rfc3339(),
                "2026-03-02T23:59:59.999999-04:00"
            );
        }
    }
    let flows = store.cashflow(day).unwrap();
    assert_eq!(flows.len(), 2);
    assert_eq!(flows[0].expenses, Decimal::from(40));
    assert_eq!(flows[0].savings_rate_percent, None);
    assert_eq!(flows[1].expenses, Decimal::from(50));
}

#[test]
fn savings_exclude_asset_trades_and_transfers_but_include_costs_and_refunds() {
    let mut dividend = op("dividend", "dividend", "100");
    dividend["movements"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"tax", "asset_id":"RUB", "account_id":"bank", "quantity":"-13"}));
    let mut trade = op("exchange", "exchange", "-1000");
    trade["movements"].as_array_mut().unwrap().extend([
        json!({"asset_id":"USD", "account_id":"bank", "quantity":"10"}),
        json!({"asset_id":"RUB", "account_id":"bank", "quantity":"-5", "kind":"commission"}),
    ]);
    let (_dir, store, day) = fixture(&[
        op("salary", "income", "800"),
        op("interest", "interest", "80"),
        op("coupon", "coupon", "20"),
        dividend,
        trade,
        op("store", "purchase", "-500.01"),
        op("return", "refund", "20.01"),
        op("fee", "fee", "-2"),
        op("in", "transfer", "700"),
        op("out", "transfer", "-900"),
        op("other", "other", "-40"),
        op("atm", "withdrawal", "-300"),
        op("cash", "deposit", "5000"),
    ]);
    let flows = store.cashflow(day).unwrap();
    let rub = &flows[0];
    assert_eq!(rub.income, Decimal::from(1000));
    assert_eq!(rub.expenses, Decimal::from(500));
    assert_eq!(rub.purchases, Decimal::new(50001, 2));
    assert_eq!(rub.fees, Decimal::from(7));
    assert_eq!(rub.taxes, Decimal::from(13));
    assert_eq!(rub.savings, Decimal::from(500));
    assert_eq!(rub.savings_rate_percent, Some(Decimal::from(50)));
    assert_eq!(rub.transfers_in, Decimal::from(700));
    assert_eq!(rub.transfers_out, Decimal::from(900));
    assert_eq!(rub.unclassified_out, Decimal::from(40));
    assert_eq!(flows[1].income, Decimal::ZERO);
}

#[test]
fn negative_savings_and_empty_period_are_distinct() {
    let (_dir, store, day) =
        fixture(&[op("salary", "income", "3"), op("coffee", "purchase", "-4")]);
    let flow = &store.cashflow(day).unwrap()[0];
    assert_eq!(flow.savings_rate_percent, Some(Decimal::new(-3333, 2)));
    let later = "2026-03-03".parse().unwrap();
    let empty = Period::new(later, later).unwrap();
    assert!(store.cashflow(empty).unwrap().is_empty());
    assert!(store.by_mcc(empty).unwrap().is_empty());
    assert!(Period::new(later, "2026-03-02".parse().unwrap()).is_err());
    assert!(
        store
            .purchases_by_mcc(day, Some(&Mcc::from("742")))
            .is_err()
    );
}
