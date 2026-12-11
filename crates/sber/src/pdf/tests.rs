use super::{Error, parse_text};
use crate::OperationKind;

const SAMPLE: &str = "Пополнение    125,00
Списание      27,01
31.03.2026 09:02 Перевод СБП     +125,00     150,00
01.04.2026 001234 Перевод от А. Анна
01.04.2026 12:30 Продукты • кешбэк 1%     27,01     122,99

01.04.2026 005678 MOSCOW SHOP. Операция по карте";

#[test]
fn reads_both_lines_and_preserves_bank_fields() {
    let statement = parse_text(SAMPLE).unwrap();
    let [transfer, purchase] = statement.operations.as_slice() else {
        panic!("ожидалось две операции")
    };
    assert_eq!((statement.incoming, statement.outgoing), (12500, 2701));
    assert_eq!(transfer.time.to_string(), "2026-03-31 09:02:00");
    assert_eq!(transfer.processed_on.to_string(), "2026-04-01");
    assert_eq!(transfer.authorization_code, "001234");
    assert_eq!(transfer.kind, OperationKind::Transfer);
    assert_eq!(transfer.counterparty.as_deref(), Some("Анна А."));
    assert_eq!(transfer.amount, 12500);
    assert_eq!(purchase.amount, -2701);
    assert_eq!(purchase.balance, 12299);
    assert_eq!(purchase.category, "Продукты");
    assert_eq!(purchase.merchant.as_deref(), Some("SHOP"));
}

#[test]
fn skips_credit_limit_changes() {
    let text = format!(
        "{SAMPLE}\n02.04.2026 10:00 Прочее  +100,00  222,99\n02.04.2026 000001 Изменение кредитного лимита"
    );
    assert_eq!(parse_text(&text).unwrap().operations.len(), 2);
}

#[test]
fn rejects_missing_details_and_mismatched_totals() {
    assert!(matches!(
        parse_text(&SAMPLE.replace("Списание      27,01", "Списание      27,02")),
        Err(Error::TotalsMismatch)
    ));
    assert!(parse_text(&SAMPLE.replace("01.04.2026 001234 Перевод от А. Анна", "")).is_err());
}
