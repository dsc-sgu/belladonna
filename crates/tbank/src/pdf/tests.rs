use super::*;

const MOVEMENT: &str = "Справка о движении средств
Исх. № TEST    03.02.2026
Номер договора: TEST
Номер лицевого счета: TEST-ACCOUNT
Дата заключения договора: 01.01.2026
Движение средств за период с 01.02.2026 по 02.02.2026
Дата и время    Дата    Сумма в валюте
01.02.2026    02.02.2026    -2.00 USD    -10.00 ₽    Магазин    0001
09:30    10:40    продолжение
Пополнения: 0,00 ₽
Расходы: 10,00 ₽";
#[test]
fn movement_reconciles_and_preserves_both_times_and_currencies() {
    let r = parse_text(MOVEMENT).unwrap();
    assert!(r.is_complete());
    let e = &r.parsed[0];
    assert_ne!(e.date, e.posted_on);
    assert_ne!(e.time, e.posted_time);
    assert_eq!(e.original.currency, "USD");
    assert_eq!(e.amount.minor, -1000);
    assert_eq!(e.description, "Магазин продолжение");
}
#[test]
fn malformed_record_does_not_consume_the_following_row() {
    let r = parse_text(&MOVEMENT.replace(
        "01.02.2026    02.02.2026",
        "01.02.2026    сломано\nисходный текст\n01.02.2026    02.02.2026",
    ))
    .unwrap();
    assert_eq!(r.unparsed.len(), 1);
    assert!(r.unparsed[0].raw.ends_with("исходный текст"));
    assert_eq!(r.parsed.len(), 1);
    assert!(!r.is_complete());
}
#[test]
fn two_pdf_rows_cannot_claim_one_csv_operation() {
    let mut rows = parse_text(MOVEMENT).unwrap().parsed;
    rows.extend(parse_text(MOVEMENT).unwrap().parsed);
    let op = crate::Operation {
        account: "Тест".into(),
        status: "Ок".into(),
        time: rows[0].date.and_time(rows[0].time.unwrap()),
        time_precision: crate::csv::TimePrecision::Minute,
        amount: Money {
            minor: -1000,
            currency: "RUB".into(),
        },
        original_amount: None,
        description: String::new(),
        kind: crate::OperationKind::Card,
        bank_category: None,
        user_category: None,
        mcc: None,
        card: None,
        message: None,
        rounding: None,
        rounded_amount: None,
        bonuses: None,
        analytics: None,
    };
    assert_eq!(
        match_csv(&rows, &[op], "Тест"),
        [CsvMatch::Ambiguous(vec![0]), CsvMatch::Ambiguous(vec![0])]
    );
}

#[test]
fn credit_keeps_points_separate_and_does_not_invent_time() {
    let credit = "03.02.26 г.
Номер договора: TEST
Оплатить до    05.02.2026
Минимальный платеж    1.00 ₽
Выписка по договору №TEST    Баллы
Кредитный лимит    50.00 ₽    Баланс на 01.02.26    10.00
Баланс на 01.02.26    - 10.00 ₽    •    Начислено    2.00
•    Поступления    0.00 ₽    •    Потрачено    1.00
•    Расходы    - 1.00 ₽    Баланс на 02.02.26    11.00
Баланс на 02.02.26    - 11.00 ₽
Операции по карте № 000000******0001
Дата и время    Дата    Сумма    Сумма
01.02.26    02.02.26    Пример    1.00 ₽    1.00 ₽";
    let r = parse_text(credit).unwrap();
    assert!(r.is_complete());
    assert_eq!(r.parsed[0].time, None);
    assert_eq!(r.parsed[0].amount.minor, -100);
    let Document::Credit(c) = r.document else {
        panic!("expected credit")
    };
    assert_eq!(c.points.closing, 1100);
}

#[test]
fn builder_matches_pdf_by_credit_contract_and_keeps_both_dates() {
    let ofx = crate::ofx::parse_text(include_str!("../../tests/fixtures/operations.ofx")).unwrap();
    let text = MOVEMENT
        .replace("договора: TEST", "договора: test-credit")
        .replace("01.02.2026    02.02.2026", "02.03.2026    03.03.2026")
        .replace("-10.00 ₽", "-250.50 ₽")
        .replace("09:30", "00:11");
    let pdf = parse_text(&text).unwrap();
    let rows = crate::Builder::new().pdf(&pdf).ofx(&ofx).unwrap().build();
    assert_eq!(rows[0].posted_on.unwrap().to_string(), "2026-03-03");
    assert_eq!(rows[0].posted_time.unwrap().to_string(), "10:40:00");
    assert_eq!(
        rows[0].occurred_at.to_rfc3339(),
        "2026-03-02T00:11:12+03:00"
    );
    assert_eq!(rows[0].card.as_deref(), Some("0001"));
    assert_eq!(rows[1].posted_on, None);
    let unrelated = parse_text(&text.replace("test-credit", "another")).unwrap();
    let rows = crate::Builder::new()
        .ofx(&ofx)
        .unwrap()
        .pdf(&unrelated)
        .build();
    assert_eq!(rows[0].posted_on, None);
}

#[test]
fn spaces_in_merchant_name_do_not_shift_card_column() {
    let report =
        parse_text(&MOVEMENT.replace("Магазин", "Магазин  TEST               CITY")).unwrap();
    assert!(report.is_complete());
    let row = &report.parsed[0];
    assert_eq!(row.description, "Магазин TEST CITY продолжение");
    assert_eq!(row.card.as_deref(), Some("0001"));
}
