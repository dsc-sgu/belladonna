use fns::Archive;

#[test]
fn decodes_receipts_without_interpreting_unknown_operation_types() {
    let archive = Archive::parse(
        r#"{
          "version":1, "accountId":"example",
          "receipts":{"42":{"key":42,"createdDate":"2026-02-13T12:34:56","totalSum":"35.21","fiscalDocumentNumber":"005"}},
          "fiscalData":{"42":{"operationType":99,"totalSum":35.21,"ecashTotalSum":"5.01",
              "fiscalDriveNumber":"001","fiscalSign":999,"items":[{"sum":3521}]}}
        }"#,
    ).unwrap();
    let receipt = archive.receipts().next().unwrap().unwrap();
    assert_eq!(receipt.key, "42");
    assert_eq!(receipt.operation_type, Some(99));
    assert_eq!(receipt.reported_total, 3521);
    assert_eq!(receipt.electronic_amount, Some(501));
    assert_eq!(receipt.identity.unwrap().document, "005");
    let items = receipt.items.unwrap();
    assert_eq!(items[0].sum, 3521);
    assert!(items[0].name.is_none());
    assert!(receipt.header.get().contains("createdDate"));
    assert!(receipt.detail.unwrap().get().contains("fiscalSign"));
}

#[test]
fn invalid_receipt_does_not_consume_the_next_header() {
    let archive = Archive::parse(
        r#"{"version":1,"receipts":{
        "a":{"key":"a","createdDate":"2026-02-13T12:34:56","totalSum":"3.001"},
        "b":{"key":"b","createdDate":"2026-02-13T12:34:56","totalSum":"3.01"}
    }}"#,
    )
    .unwrap();
    let mut receipts = archive.receipts();
    assert!(matches!(receipts.next(), Some(Err(fns::Error::Invalid(_)))));
    let receipt = receipts.next().unwrap().unwrap();
    assert_eq!(receipt.key, "b");
    assert_eq!(receipt.reported_total, 301);
    assert!(receipt.detail.is_none());
}
