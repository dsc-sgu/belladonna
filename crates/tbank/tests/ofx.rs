use tbank::ofx;

const XML: &str = include_str!("fixtures/operations.ofx");

#[test]
fn separates_points_from_cash_without_losing_account_or_time() {
    let report = ofx::parse(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/operations.ofx"
    ))
    .unwrap();
    assert_eq!(report.unparsed.len(), 0);
    let [credit, debit] = report.statements.as_slice() else {
        panic!("ожидалось два счёта")
    };
    assert_eq!(credit.account_id, "test-credit");
    assert_eq!(credit.account_type.as_deref(), Some("CREDITLINE"));
    assert_eq!(
        credit.start.as_ref().unwrap().date.to_string(),
        "2026-02-28"
    );
    assert_eq!(
        credit.end.as_ref().unwrap().time.unwrap().to_string(),
        "12:34:56.123"
    );
    let [buy] = credit.entries.as_slice() else {
        panic!("ожидалась покупка")
    };
    assert_eq!(buy.fitid, "op-1");
    assert_eq!(buy.amount_minor, -25050);
    assert_eq!(buy.posted.date.to_string(), "2026-03-02");
    assert_eq!(buy.posted.time.unwrap().to_string(), "00:11:12");
    assert_eq!(buy.posted.offset.unwrap().local_minus_utc(), 10800);
    assert_eq!(buy.name.as_deref(), Some("Кафе & чай"));
    assert!(buy.raw.contains("&amp;"));
    assert_eq!(buy.category.as_deref(), Some("Рестораны"));
    assert_eq!(buy.currency.as_ref().unwrap().rate, "1.0");
    assert_eq!(credit.bonuses[0].fitid, "points");
    assert!(debit.bonuses.is_empty());
    assert_eq!(debit.entries[0].amount_minor, 1000);
}

#[test]
fn invalid_movements_are_reported_with_source_and_do_not_swallow_other_rows() {
    for (old, new) in [
        ("-250.5000", "-250.001"),
        ("-250.5000", "0"),
        ("-250.5000", "250"),
        ("20260302", "20260230"),
        ("+3:MSK]</DTPOSTED>", "+30:MSK]</DTPOSTED>"),
    ] {
        let report = ofx::parse_text(&XML.replacen(old, new, 1)).unwrap();
        let [err] = report.unparsed.as_slice() else {
            panic!("ошибка не выделена: {new}")
        };
        assert_eq!(err.line, 14);
        assert!(err.raw.contains("<FITID>op-1</FITID>"));
        assert_eq!(report.statements[0].bonuses.len(), 1);
        assert_eq!(report.statements[1].entries.len(), 1);
    }
}

#[test]
fn another_bank_does_not_inherit_tbank_memo_or_bonus_rules() {
    let report = ofx::parse_text(&XML.replace("T-BANK", "OTHER")).unwrap();
    let purchase = &report.statements[0].entries[0];
    assert_eq!(purchase.category, None);
    assert_eq!(purchase.memo.as_deref(), Some("Рестораны"));
    assert_eq!(report.unparsed.len(), 1);
}

#[test]
fn rejects_invalid_xml_duplicate_accounts_and_bank_errors() {
    assert!(ofx::parse_text(&XML.replace("</NAME>", "</TYPO>")).is_err());
    assert!(
        ofx::parse_text(&XML.replace("</BANKACCTFROM>", "</BANKACCTFROM><BANKACCTFROM/>")).is_err()
    );
    assert!(ofx::parse_text(&XML.replace("<CODE>0", "<CODE>1")).is_err());
}
