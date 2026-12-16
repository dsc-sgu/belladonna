use super::{FileError, parse_text};
use crate::OperationKind;

const CREDIT: &str = "Справка о движении средств
Номер договора: TEST-01
Дата операции    Документ    Назначение платежа
Российские рубли    Валюта
02.03.2026 10:11:12 0007 Перевод №test-1
Получатель: Анна Алексеевна Т.
-1 200,50 ₽   -1 200,50 ₽
Итого зачислений за период: 0,00
Итого списаний за период: 1 200,50";

#[test]
fn transfer_in_credit_statement() {
    let report = parse_text(CREDIT).unwrap();
    assert!(report.statement.account.is_none());
    assert_eq!(report.statement.operation_offset, None);
    assert_eq!(report.running_balances_match(), None);
    assert_eq!(report.parsed[0].processed_at, None);
    assert_eq!(report.parsed[0].balance_after, None);
    assert_eq!(report.statement.contract.as_deref(), Some("TEST-01"));
    assert!(report.is_complete());
    let [op] = report.parsed.as_slice() else {
        panic!("ожидалась одна операция")
    };
    assert_eq!(op.kind, OperationKind::Transfer);
    assert_eq!(op.document, "0007");
    assert_eq!(op.counterparty.as_deref(), Some("Анна Т."));
    assert_eq!(op.reference.as_deref(), Some("test-1"));
    assert_eq!(op.amount, -120_050);
    assert_eq!(
        op.description,
        "Перевод №test-1 Получатель: Анна Алексеевна Т."
    );
}

#[test]
fn reports_unbalanced_totals_without_losing_operations() {
    let report = parse_text(&CREDIT.replace("-1 200,50", "-1 200,49")).unwrap();
    assert!(!report.is_complete());
    assert_eq!(report.unparsed, []);
    assert_eq!(report.parsed.len(), 1);
    assert_eq!(report.statement.outgoing, 120_050);
    assert_eq!(report.parsed_totals(), (0, 120_049));
}

#[test]
fn preserves_rejected_records_and_resumes_at_the_next_operation() {
    let malformed = "  02.03.2026 10:11 bad-id  начало  \n  продолжение  ";
    let no_amount = "02.03.2026 10:12:00 0008 текст\nнет суммы";
    let duplicate = "02.03.2026 10:13:00 0007 дубль +1,00 ₽";
    let purchase = "02.03.2026 10:14:00 0009 ещё одна операция -1,00 ₽";
    let text = CREDIT.replace(
        "Итого зачислений",
        &format!("{malformed}\n{no_amount}\n{duplicate}\n{purchase}\nИтого зачислений"),
    );
    let report = parse_text(&text.replace(
        "Итого списаний за период: 1 200,50",
        "Итого списаний за период: 1 201,50",
    ))
    .unwrap();
    let [first, last] = report.parsed.as_slice() else {
        panic!("ожидались две корректные записи");
    };
    assert_eq!(
        first.raw,
        CREDIT
            .lines()
            .skip(4)
            .take(3)
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert_eq!(last.raw, purchase);
    assert_eq!(last.kind, OperationKind::Other);
    let errors: Vec<_> = report
        .unparsed
        .iter()
        .map(|e| (e.line, e.raw.as_str(), e.reason.as_str()))
        .collect();
    assert_eq!(
        errors,
        [
            (8, malformed, "начало операции"),
            (10, no_amount, "нет суммы операции"),
            (12, duplicate, "повтор номера документа")
        ]
    );
    assert_eq!(report.parsed_totals(), (0, 120_150));
    assert!(!report.is_complete());
}

#[test]
fn distinguishes_card_payments_and_both_kinds_of_refund() {
    for (label, kind) in [
        ("Оплата", OperationKind::Card),
        ("Возврат оплаты", OperationKind::CardRefund),
        ("Частичный возврат оплаты", OperationKind::CardRefund),
    ] {
        let raw = format!(
            "02.03.2026 10:11:12 0007 {label} товаров по карте 1234 сумма 1,00 в SHOP дата 2026-03-02 время 10:00:00 +1,00 ₽"
        );
        assert_eq!(super::operation(&raw).unwrap().kind, kind);
    }
}

#[test]
fn rejects_documents_without_statement_identifiers() {
    assert!(matches!(
        parse_text(&CREDIT.replace("Номер договора: TEST-01", "")),
        Err(FileError::Invalid(_))
    ));
}

#[test]
fn keeps_wrapped_reference_and_end_of_accrual_period_inside_the_row() {
    let input = CREDIT.replace("02.03.2026 10:11:12 0007 Перевод №test-1\nПолучатель: Анна Алексеевна Т.", "02.03.2026 10:11:12 0007 Выплата процентов по счёту 0000 за период с 01.01.2026 по\n31.01.2026. Без НДС.\nДоговор TEST-\n01-02-\nEND");
    let report = parse_text(&format!("Служебная шапка\n{input}\nПодпись документа")).unwrap();
    assert!(report.is_complete());
    assert_eq!(
        report.parsed[0].accrual_period.unwrap().1.to_string(),
        "2026-01-31"
    );
    assert!(!report.parsed[0].raw.contains("Подпись"));
}

const EXTENDED: &str = "Справка о движении средств
Номер договора: TEST-02
Входящий остаток: 0.00 ₽
Дата операции     Сумма операции
(МСК)    Назначение     Остаток после
Документ    Российские    Валюта
Дата обработки     платежа    операции
рубли
операции
02.03.2026 23:59:59    000000001    Перевод     - 1 200.50 ₽    - 12.00 USD    - 200.50 ₽
03.03.2026 00:00:05    02    №test-2
Получатель: Анна Т.
02.03.2026 10:11:12    0000000010    Пополнение    + 1 000.00 ₽    + 1 000.00 ₽    1 000.00 ₽
02.03.2026 10:11:12    1
Итого зачислений за период: 1 000.00 ₽
Итого списаний за период: 1 200.50 ₽
Исходящий остаток: -200.50 ₽";

#[test]
fn separates_processing_time_and_balance_from_payment_fields() {
    let report = parse_text(EXTENDED).unwrap();
    assert!(report.is_complete());
    assert_eq!(report.running_balances_match(), Some(true));
    assert_eq!(
        report.statement.operation_offset.unwrap().local_minus_utc(),
        10800
    );
    let [debit, credit] = report.parsed.as_slice() else {
        panic!("ожидались две операции")
    };
    assert_eq!(debit.document, "00000000102");
    assert_eq!(debit.time.to_string(), "2026-03-02 23:59:59");
    assert_eq!(
        debit.processed_at.unwrap().to_string(),
        "2026-03-03 00:00:05"
    );
    assert_eq!(debit.amount, -120_050);
    assert_eq!(debit.original_amount, Some((-1200, "USD".to_owned())));
    assert_eq!(debit.balance_after, Some(-20_050));
    assert_eq!(debit.description, "Перевод №test-2 Получатель: Анна Т.");
    assert_eq!(debit.kind, OperationKind::Transfer);
    assert_eq!(credit.document, "00000000101");
    assert_eq!(credit.description, "Пополнение");
}

#[test]
fn checks_intermediate_balances_independently_of_totals() {
    let text = EXTENDED.replace("    1 000.00 ₽\n", "    1 000.01 ₽\n");
    let report = parse_text(&text).unwrap();
    assert!(report.is_complete());
    assert_eq!(report.balances_match(), Some(true));
    assert_eq!(report.running_balances_match(), Some(false));
}

#[test]
fn joins_uuid_across_five_lines_without_absorbing_payment_details() {
    let text = EXTENDED
        .replace("0000000010    Пополнение", "abcdef01-    Пополнение")
        .replace(
            "10:11:12    1\n",
            "10:11:12    1234-\n5678-\n9abc-00000\n0000012\n",
        );
    let report = parse_text(&text).unwrap();
    assert!(report.is_complete());
    let op = &report.parsed[1];
    assert_eq!(op.document, "abcdef01-1234-5678-9abc-000000000012");
    assert_eq!(op.description, "Пополнение");
    assert!(op.raw.ends_with("0000012"));
    let broken = parse_text(&text.replace("0000012\n", "\n")).unwrap();
    assert_eq!(broken.unparsed[0].reason, "номер документа");
}

#[test]
fn does_not_append_numeric_purpose_to_complete_document_number() {
    let text = EXTENDED.replace("0000000010    Пополнение", "00000000101    Пополнение");
    let report = parse_text(&text).unwrap();
    assert_eq!(report.parsed[1].document, "00000000101");
    assert_eq!(report.parsed[1].description, "Пополнение 1");
}

#[test]
fn malformed_extended_rows_do_not_hide_the_next_operation() {
    for (from, to) in [
        ("03.03.2026 00:00:05", "31.02.2026 00:00:05"),
        ("    - 200.50 ₽", ""),
        ("- 200.50 ₽", "- 200.50 USD"),
        ("02    №test-2", "XX    №test-2"),
    ] {
        let text = EXTENDED.replace(from, to);
        let report = parse_text(&text).unwrap();
        assert!(!report.is_complete());
        assert_eq!(report.parsed.len(), 1);
        assert_eq!(report.parsed[0].document, "00000000101");
        assert_eq!(report.unparsed.len(), 1);
        assert_eq!(report.unparsed[0].line, 10);
        assert_eq!(
            report.unparsed[0].raw,
            text.lines().skip(9).take(3).collect::<Vec<_>>().join("\n")
        );
    }
}

#[test]
fn removes_only_the_page_footer_and_preserves_line_numbers() {
    let mut page = "1\nПеревод\n1\n".to_owned();
    super::strip_page_number(&mut page, 1);
    assert_eq!(page, "1\nПеревод\n\n");
    let mut other = "Перевод\n001\n".to_owned();
    super::strip_page_number(&mut other, 1);
    assert_eq!(other, "Перевод\n001\n");
}

mod builder;

fn extended_debit(purpose: &str) -> crate::Operation {
    super::extended::operation(&format!(
        "02.03.2026 10:11:12    00000000001    {purpose}    - 1.00 ₽    - 1.00 ₽    0.00 ₽\n02.03.2026 10:11:13"
    )).unwrap()
}

#[test]
fn extended_merchant_names_are_purchases_only_for_debits() {
    for name in ["Магазин у дома", "Ozon"] {
        let op = extended_debit(name);
        assert_eq!(op.kind, OperationKind::Card);
        assert_eq!(op.description, name);
        assert_eq!(op.merchant.as_deref(), Some(name));
        assert!(op.card.is_none());
    }
    let incoming = parse_text(&EXTENDED.replace("Пополнение", "Магазин у дома")).unwrap();
    assert_eq!(incoming.parsed[1].kind, OperationKind::Other);
    assert!(incoming.parsed[1].merchant.is_none());
}

#[test]
fn extended_bank_operations_are_not_merchant_names() {
    for (purpose, kind) in [
        ("Перевод №test-1 по QR (СБЕР)", OperationKind::Transfer),
        ("Перевод по СБП", OperationKind::Transfer),
        ("Перевод собственных средств", OperationKind::OwnTransfer),
        ("Комиссия за обслуживание", OperationKind::Fee),
        ("Погашение кредита", OperationKind::CreditRepay),
        ("Снятие наличных", OperationKind::Atm),
    ] {
        let op = extended_debit(purpose);
        assert_eq!(op.kind, kind, "{purpose}");
        assert!(op.merchant.is_none());
    }
}
