use rust_decimal::Decimal;

const DOCUMENTS: &str = r#"[{
    "fiscalDriveNumber":"001","fiscalDocumentNumber":5,"fiscalSign":"0009",
    "dateTime":"2026-02-13T12:34:56","operationType":99,"totalSum":100,
    "ecashTotalSum":95.01,"cashTotalSum":4.99,
    "items":[{"sum":100,"price":100,"quantity":1.000000000000000001}]
}]"#;

#[test]
fn integer_rubles_and_fractional_quantity_are_exact() {
    let receipt = fns::parse(DOCUMENTS).unwrap().pop().unwrap();
    assert_eq!(receipt.id(), "001:5:0009");
    assert_eq!(receipt.operation_type, 99);
    assert_eq!(receipt.total_sum, Decimal::from(100));
    assert_eq!(receipt.ecash_total_sum, Some(Decimal::new(9501, 2)));
    assert_eq!(receipt.prepaid_sum, None);
    assert_eq!(
        receipt.items[0].quantity.to_string(),
        "1.000000000000000001"
    );
}

#[test]
fn rejects_invalid_money_and_incomplete_identity() {
    for amount in ["3.001", "-1", r#""100""#] {
        assert!(fns::parse(&DOCUMENTS.replace(":100,", &format!(":{amount},"))).is_err());
    }
    assert!(fns::parse(&DOCUMENTS.replace("0009", "")).is_err());
    assert!(fns::parse(r#"{"version":1,"receipts":{}}"#).is_err());
}
