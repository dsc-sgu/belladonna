use belladonna::application::Application;

#[tokio::test]
async fn repeated_ofx_import_preserves_one_bank_entry_and_its_amount() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = dir.path().join("Выписка.ofx");
    std::fs::write(&path, "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>RUB\n<BANKACCTFROM><BANKID>fixture-bank\n<ACCTID>42\n<ACCTTYPE>CHECKING\n</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT\n<DTPOSTED>20260328183000[3:MSK]\n<TRNAMT>-250.00\n<FITID>op-42\n<NAME>Магазин\n</STMTTRN></BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>").unwrap();
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    let status = app.sync_run().await.unwrap();
    assert_eq!(
        status.connections[0].read_status.as_deref(),
        Some("succeeded")
    );
    let first = app.list_bank_entries().await.unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].signed_amount_minor, -25_000);
    assert_eq!(first[0].accounting_date, "2026-03-28");
    assert_eq!(first[0].currency_code, "RUB");
    app.sync_run().await.unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    let repeated = reopened.list_bank_entries().await.unwrap();
    assert_eq!(repeated, first);
}
