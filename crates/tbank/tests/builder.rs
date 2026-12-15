use tbank::{BankOperation, Builder, csv, ofx};

const OFX: &str = include_str!("fixtures/operations.ofx");
const HEADER: &str = "Имя счёта;Статус;Дата операции;Сумма в валюте счёта;Валюта счёта;Сумма операции;Валюта операции;Категория по-умолчанию;Ваша категория;Описание;MCC;Номер карты;Сообщение;Бонусы (включая кэшбэк);Учёт в аналитике\n";
const BUY: &str = "Основной;Ок;02.03.2026 00:11:12;-250,50;RUB;-2,50;EUR;Кафе;Обеды;Кофейня;5812;*0123;текст;3;Нет\n";

#[test]
fn merges_account_amount_and_local_second_without_replacing_ofx_identity() {
    let ofx = ofx::parse_text(OFX).unwrap();
    let csv = csv::parse_text(&format!("{HEADER}{BUY}")).unwrap();
    let operations: Vec<BankOperation> = Builder::new().csv(&csv).ofx(&ofx).unwrap().build();
    let [buy, cashback] = operations.as_slice() else {
        panic!("ожидались только два денежных движения")
    };
    assert_eq!(buy.account_id, "test-credit");
    assert_eq!(buy.external_id, "op-1");
    assert_eq!(buy.occurred_at.to_rfc3339(), "2026-03-02T00:11:12+03:00");
    assert_eq!(buy.amount.minor, -25050);
    assert_eq!(buy.amount.currency, "RUB");
    assert_eq!(buy.description.as_deref(), Some("Кафе & чай"));
    assert_eq!(buy.bank_category.as_deref(), Some("Рестораны"));
    assert_eq!(buy.user_category.as_deref(), Some("Обеды"));
    assert_eq!(buy.mcc.as_deref(), Some("5812"));
    assert_eq!(buy.card.as_deref(), Some("*0123"));
    assert_eq!(buy.original_amount.as_ref().unwrap().currency, "EUR");
    assert_eq!(buy.original_amount.as_ref().unwrap().minor, -250);
    assert_eq!(buy.account_name.as_deref(), Some("Основной"));
    assert_eq!(buy.analytics, Some(false));
    assert_eq!(cashback.account_id, "test-debit");
    assert_eq!(cashback.external_id, "op-1");
    assert!(cashback.account_name.is_none());
    assert_eq!(cashback.bank_category.as_deref(), Some("Бонусы"));
}

#[test]
fn ambiguous_rows_on_either_side_are_never_attached() {
    let ofx = ofx::parse_text(OFX).unwrap();
    let csv = csv::parse_text(&format!("{HEADER}{BUY}{BUY}")).unwrap();
    let operations = Builder::new().ofx(&ofx).unwrap().csv(&csv).build();
    assert!(operations.iter().all(|r| r.account_name.is_none()));

    let xml = OFX
        .replace("20260311121314.000", "20260302001112.321")
        .replace("<TRNAMT>10", "<TRNAMT>-250.5")
        .replace(
            "<TRNTYPE>CREDIT</TRNTYPE><DTPOSTED>20260302001112.321",
            "<TRNTYPE>DEBIT</TRNTYPE><DTPOSTED>20260302001112.321",
        );
    let ofx = ofx::parse_text(&xml).unwrap();
    let csv = csv::parse_text(&format!("{HEADER}{BUY}")).unwrap();
    let operations = Builder::new().ofx(&ofx).unwrap().csv(&csv).build();
    assert!(operations.iter().all(|r| r.account_name.is_none()));
}

#[test]
fn refuses_to_invent_the_time_or_offset_of_an_ofx_operation() {
    let csv = csv::parse_text(HEADER).unwrap();
    for value in ["20260302", "20260302001112"] {
        let ofx = ofx::parse_text(&OFX.replace("20260302001112.000[+3:MSK]", value)).unwrap();
        assert_eq!(
            Builder::new().csv(&csv).ofx(&ofx).unwrap_err(),
            tbank::BuildError::MissingTimestamp
        );
    }
}

#[test]
fn csv_never_creates_movements_and_missing_seconds_do_not_mean_midnight() {
    let ofx = ofx::parse_text(&OFX.replace("20260302001112", "20260302000000")).unwrap();
    let midnight = BUY.replace("00:11:12", "00:00:00");
    let rows = [
        BUY.replace(" 00:11:12", ""),
        BUY.replace("00:11:12", "00:00"),
        midnight.replace("Ок", "Ошибка"),
        midnight.replace("-250,50", "0"),
        midnight.replace("-250,50", "250,50"),
        midnight.replace("RUB", "USD"),
        "неверная строка\n".to_owned(),
    ]
    .concat();
    let csv = csv::parse_text(&format!("{HEADER}{rows}")).unwrap();
    let operations = Builder::new().ofx(&ofx).unwrap().csv(&csv).build();
    assert_eq!(operations.len(), 2);
    assert!(operations.iter().all(|r| r.account_name.is_none()));
}

#[test]
fn overlapping_files_reconcile_fields_independently_in_any_order() {
    let ofx = ofx::parse_text(OFX).unwrap();
    let first = csv::parse_text(&format!("{HEADER}{BUY}")).unwrap();
    let update = BUY.replace("Кофейня", "Кафе").replace("Обеды", "Еда");
    let other = csv::parse_text(&format!("{HEADER}{update}")).unwrap();
    let rows = Builder::new()
        .csv(&first)
        .ofx(&ofx)
        .unwrap()
        .csv(&other)
        .ofx(&ofx)
        .unwrap()
        .build();
    let reverse = Builder::new()
        .csv(&other)
        .csv(&first)
        .ofx(&ofx)
        .unwrap()
        .build();
    assert_eq!(rows, reverse);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].description.as_deref(), Some("Кафе & чай"));
    assert_eq!(rows[0].mcc.as_deref(), Some("5812"));
    assert_eq!(rows[0].user_category, None);
}

#[test]
fn rejects_conflicting_amount_for_same_account_and_id() {
    let ofx = ofx::parse_text(OFX).unwrap();
    let conflict = ofx::parse_text(&OFX.replace("-250.5000", "-100")).unwrap();
    assert_eq!(
        Builder::new()
            .ofx(&ofx)
            .unwrap()
            .ofx(&conflict)
            .unwrap_err(),
        tbank::BuildError::ConflictingEntry
    );
}

#[test]
fn supplements_alone_never_create_operations() {
    let csv = csv::parse_text(&format!("{HEADER}{BUY}")).unwrap();
    assert_eq!(Builder::new().csv(&csv).build().len(), 0);
}
