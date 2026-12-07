use super::{FileError, parse_bytes};

const CSV: &str = include_str!("../../tests/fixtures/operations.csv");

#[test]
fn accepts_utf8_bom_and_windows_1251() {
    let expected = parse_bytes(CSV.as_bytes()).unwrap();
    let with_bom = format!("\u{feff}{CSV}");
    assert_eq!(parse_bytes(with_bom.as_bytes()).unwrap(), expected);
    let (bytes, _, replaced) = encoding_rs::WINDOWS_1251.encode(CSV);
    assert!(!replaced);
    assert_eq!(parse_bytes(&bytes).unwrap(), expected);
}

#[test]
fn rejects_missing_header_or_invalid_amount() {
    assert!(matches!(
        parse_bytes(b"FITID;TRNAMT\n"),
        Err(FileError::MissingColumn(_))
    ));
    let bad = CSV.replacen("-1 250,50", "-12,345", 1);
    let report = parse_bytes(bad.as_bytes()).unwrap();
    assert_eq!(report.parsed.len(), 2);
    assert_eq!(report.unparsed.len(), 2);
    assert_eq!(report.unparsed[0].line, 2);
    assert_eq!(report.unparsed[0].raw, bad.lines().nth(1).unwrap());
    assert!(report.unparsed[0].reason.contains("Сумма в валюте счёта"));
}

#[test]
fn keeps_raw_multiline_records_and_parses_bank_refusals() {
    let raw = "  Без счёта;\"первая строка\r\nвторая; строка\"  ";
    let input = format!(
        "Имя счёта;Статус;Дата операции;Сумма в валюте счёта;Валюта счёта\r\n\r\n{raw}\r\nСчёт;Отказ;02.03.2026;-10;RUB\r\nкороткая"
    );
    let report = parse_bytes(input.as_bytes()).unwrap();
    assert_eq!(report.parsed.len(), 1);
    assert_eq!(report.parsed[0].status, "Отказ");
    assert_eq!(
        report
            .unparsed
            .iter()
            .map(|r| (r.line, r.raw.as_str()))
            .collect::<Vec<_>>(),
        [(3, raw), (6, "короткая")]
    );
}
