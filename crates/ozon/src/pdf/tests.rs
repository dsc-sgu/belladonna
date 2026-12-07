use super::{FileError, parse_text};
use crate::OperationKind;

const CREDIT: &str = "Справка о движении средств
Номер договора: TEST-01
Итого зачислений за период: 0,00
Итого списаний за период: 1 200,50
02.03.2026 10:11:12 0007 Перевод №test-1
Получатель: Анна Алексеевна Т.
-1 200,50 ₽   -1 200,50 ₽";

#[test]
fn transfer_in_credit_statement() {
    let report = parse_text(CREDIT).unwrap();
    assert!(report.statement.account.is_none());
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
    let text = format!("{CREDIT}\n{malformed}\n{no_amount}\n{duplicate}\n{purchase}");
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
        CREDIT.lines().skip(4).collect::<Vec<_>>().join("\n")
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
