use super::{CREDIT, EXTENDED, parse_text};
use crate::{BankOperation, BuildError, Builder, Operation, OperationKind, ParseReport};
use chrono::FixedOffset;

fn classic() -> ParseReport<Operation> {
    let text = CREDIT
        .replace("TEST-01", "TEST-02")
        .replace("10:11:12 0007", "23:59:53 00000000102")
        .replace("Перевод №test-1", "Перевод №test-1 через QR СБП");
    parse_text(&text).unwrap()
}

#[test]
fn overlapping_forms_are_idempotent_and_order_independent() {
    let classic = classic();
    let extended = parse_text(EXTENDED).unwrap();
    let rows: Vec<BankOperation> = Builder::new()
        .pdf(&classic)
        .unwrap()
        .pdf(&extended)
        .unwrap()
        .build();
    let reversed = Builder::new()
        .pdf(&extended)
        .unwrap()
        .pdf(&classic)
        .unwrap()
        .pdf(&extended)
        .unwrap()
        .build();
    assert_eq!(rows, reversed);
    assert_eq!(rows.len(), 2);
    let row = rows
        .iter()
        .find(|r| r.external_id == "00000000102")
        .unwrap();
    assert_eq!(row.bank_id, "OZON-BANK");
    assert_eq!(row.account_id, "TEST-02");
    assert_eq!(row.occurred_at.to_rfc3339(), "2026-03-02T23:59:59+03:00");
    assert_eq!(row.amount.minor, -120_050);
    assert_eq!(row.amount.currency, "RUB");
    assert_eq!(row.original_amount.as_ref().unwrap().currency, "USD");
    assert_eq!(row.balance_after.as_ref().unwrap().minor, -20_050);
    assert_eq!(row.posted_on.unwrap().to_string(), "2026-03-03");
    assert_eq!(row.posted_time.unwrap().to_string(), "00:00:05");
    assert_eq!(row.kind, Some(OperationKind::Transfer));
    assert_eq!(row.reference.as_deref(), Some("test-2"));
    assert_eq!(row.channel.as_deref(), Some("СБП"));
}

#[test]
fn classic_pdf_alone_uses_moscow_time_without_changing_the_report() {
    let old = classic();
    let rows = Builder::new().pdf(&old).unwrap().build();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].occurred_at.to_rfc3339(),
        "2026-03-02T23:59:53+03:00"
    );
    assert_eq!(rows[0].posted_on, None);
    assert_eq!(rows[0].balance_after, None);
    assert_eq!(old.statement.operation_offset, None);
}

#[test]
fn explicit_statement_offset_takes_priority_over_moscow_time() {
    let mut report = parse_text(EXTENDED).unwrap();
    report.statement.operation_offset = FixedOffset::east_opt(4 * 3600);
    let rows = Builder::new().pdf(&report).unwrap().build();
    assert_eq!(rows[0].occurred_at.offset().local_minus_utc(), 14_400);
}

#[test]
fn same_document_on_different_accounts_creates_separate_owned_rows() {
    let rows = {
        let mut a = parse_text(EXTENDED).unwrap();
        a.statement.account = Some("account-1".into());
        let mut b = parse_text(EXTENDED).unwrap();
        b.statement.account = Some("account-2".into());
        Builder::new().pdf(&a).unwrap().pdf(&b).unwrap().build()
    };
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].account_id, "account-1");
    assert_eq!(rows[2].account_id, "account-2");
}

#[test]
fn rejects_time_drift_and_amount_conflicts() {
    let new = parse_text(EXTENDED).unwrap();
    let mut too_early = classic();
    too_early.parsed[0].time -= chrono::TimeDelta::seconds(1);
    let shifted = parse_text(&EXTENDED.replace("23:59:59", "23:59:58")).unwrap();
    let mut wrong_amount = classic();
    wrong_amount.parsed[0].amount -= 1;
    wrong_amount.statement.outgoing += 1;
    for conflict in [too_early, shifted, wrong_amount] {
        assert_eq!(
            Builder::new()
                .pdf(&new)
                .unwrap()
                .pdf(&conflict)
                .unwrap_err(),
            BuildError::ConflictingEntry
        );
    }
}

#[test]
fn rejects_incomplete_statements_and_broken_running_balance() {
    let mut report = parse_text(EXTENDED).unwrap();
    report.parsed[0].balance_after = Some(0);
    assert_eq!(
        Builder::new().pdf(&report).unwrap_err(),
        BuildError::InconsistentBalances
    );
    report.parsed.pop();
    assert_eq!(
        Builder::new().pdf(&report).unwrap_err(),
        BuildError::IncompleteStatement
    );
}

fn overlapping_purchases() -> (ParseReport<Operation>, ParseReport<Operation>) {
    let old = parse_text(
        &CREDIT
            .replace("TEST-01", "TEST-02")
            .replace("10:11:12 0007", "23:59:59 00000000102")
            .replace(
                "Перевод №test-1\nПолучатель: Анна Алексеевна Т.",
                "Оплата на Платформе Ozon, заказ № TEST-01.",
            ),
    )
    .unwrap();
    let new = parse_text(
        &EXTENDED
            .replace("Перевод     -", "Ozon     -")
            .replace("- 12.00 USD", "- 1 200.50 ₽")
            .replace("02    №test-2\nПолучатель: Анна Т.", "02"),
    )
    .unwrap();
    (old, new)
}

#[test]
fn explicit_order_takes_precedence_over_inferred_card_purchase() {
    let (old, new) = overlapping_purchases();
    let rows = Builder::new().pdf(&new).unwrap().pdf(&old).unwrap().build();
    let debit = rows.iter().find(|row| row.amount.minor < 0).unwrap();
    assert_eq!(debit.kind, Some(OperationKind::OzonOrder));
    assert_eq!(debit.reference.as_deref(), Some("TEST-01"));
}

#[test]
fn different_document_numbers_can_describe_one_purchase_in_two_forms() {
    let (mut old, new) = overlapping_purchases();
    old.parsed[0].document = "classic".into();
    let rows = Builder::new().pdf(&old).unwrap().pdf(&new).unwrap().build();
    assert_eq!(rows.len(), 2);
    let debit = rows.iter().find(|row| row.amount.minor < 0).unwrap();
    assert_eq!(debit.external_id, "00000000102");
    assert_eq!(debit.kind, Some(OperationKind::OzonOrder));
    assert_eq!(debit.reference.as_deref(), Some("TEST-01"));
    assert_eq!(debit.merchant.as_deref(), Some("Ozon"));
    assert_eq!(
        rows,
        Builder::new().pdf(&new).unwrap().pdf(&old).unwrap().build()
    );
}

#[test]
fn different_currencies_times_or_ambiguous_pairs_are_not_merged() {
    let (mut old, new) = overlapping_purchases();
    old.parsed[0].document = "classic".into();
    let (mut another, _) = overlapping_purchases();
    another.parsed[0].document = "another".into();
    assert_eq!(
        Builder::new()
            .pdf(&new)
            .unwrap()
            .pdf(&old)
            .unwrap()
            .pdf(&another)
            .unwrap()
            .build()
            .len(),
        4
    );
    another.parsed[0].time += chrono::TimeDelta::seconds(1);
    assert_eq!(
        Builder::new()
            .pdf(&new)
            .unwrap()
            .pdf(&another)
            .unwrap()
            .build()
            .len(),
        3
    );
    old.parsed[0].original_amount = Some((-1200, "USD".into()));
    assert_eq!(
        Builder::new()
            .pdf(&new)
            .unwrap()
            .pdf(&old)
            .unwrap()
            .build()
            .len(),
        3
    );
}
