use std::path::Path;
use tbank::{Money, OperationKind, csv::parse};

#[test]
fn mixed_accounts_currencies_and_repeated_rows() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/operations.csv");
    let result = parse(path).unwrap();
    let [buy, transfer, repeated] = result.parsed.as_slice() else {
        panic!("ожидалось три операции")
    };
    assert_eq!(result.unparsed.len(), 1);
    assert_eq!(result.unparsed[0].line, 3);
    assert_eq!(buy.status, "Ок");
    assert_eq!(buy, repeated);
    assert_eq!(buy.account, "Основной");
    assert_eq!(buy.time.to_string(), "2026-03-02 10:11:12");
    assert_eq!(
        buy.amount,
        Money {
            minor: -125_050,
            currency: "RUB".into()
        }
    );
    assert_eq!(
        buy.original_amount,
        Some(Money {
            minor: -1250,
            currency: "EUR".into()
        })
    );
    assert_eq!(buy.bank_category.as_deref(), Some("Покупки"));
    assert_eq!(buy.user_category.as_deref(), Some("Поездка"));
    assert_eq!(buy.description, "Кафе; у моря");
    assert_eq!(buy.mcc.as_deref(), Some("0123"));
    assert_eq!(buy.card.as_deref(), Some("*0001"));
    assert_eq!(transfer.account, "Запасной");
    assert_eq!(transfer.amount.minor, 10_000);
    assert_eq!(transfer.kind, OperationKind::OwnTransfer);
    assert!(transfer.original_amount.is_none());
    assert!(transfer.mcc.is_none());
}
