use belladonna::application::Application;

fn statement_file(directory: &std::path::Path) -> std::path::PathBuf {
    let path = directory.join("Выписка.ofx");
    std::fs::write(&path, "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>RUB\n<BANKACCTFROM><BANKID>fixture-bank\n<ACCTID>42\n<ACCTTYPE>CHECKING\n</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT\n<DTPOSTED>20260328183000[3:MSK]\n<TRNAMT>-250.00\n<FITID>op-42\n<NAME>Магазин\n</STMTTRN></BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>").unwrap();
    path
}

#[tokio::test]
async fn repeated_ofx_import_preserves_one_bank_entry_and_its_amount() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = statement_file(dir.path());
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

#[tokio::test]
async fn saved_statement_can_be_posted_once_without_its_file() {
    use belladonna::application::{AccountDraft, AccountType, PostingSide};

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = statement_file(dir.path());
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    app.sync_run().await.unwrap();
    let entry = app.list_bank_entries().await.unwrap().pop().unwrap();
    std::fs::remove_file(path).unwrap();

    let book = app.create_book("Дом").await.unwrap();
    let account = app
        .configure_account(AccountDraft {
            book_id: book.id.clone(),
            name: "Банк".into(),
            account_type: AccountType::Asset,
            starts_on: "2026-03-01".into(),
            opening_minor: Some(100_000),
        })
        .await
        .unwrap();
    assert_eq!(
        app.account_balance(&account.id, "2026-03-28")
            .await
            .unwrap(),
        100_000
    );
    let entries = [entry.id];
    assert!(
        app.post_saved_bank_entries(&book.id, &entries)
            .await
            .is_err()
    );
    app.map_bank_account(&book.id, &entry.bank_account_id, &account.id)
        .await
        .unwrap();
    let invalid_batch = [entries[0].clone(), "missing".into()];
    assert!(
        app.post_saved_bank_entries(&book.id, &invalid_batch)
            .await
            .is_err()
    );
    assert_eq!(app.book_journal(&book.id).await.unwrap().len(), 1);

    let reopened = Application::open(dir.path(), false).await.unwrap();
    let (first, repeated) = tokio::join!(
        app.post_saved_bank_entries(&book.id, &entries),
        reopened.post_saved_bank_entries(&book.id, &entries)
    );
    let first = first.unwrap();
    assert_eq!(first, repeated.unwrap());
    assert_eq!(
        reopened
            .account_balance(&account.id, "2026-03-28")
            .await
            .unwrap(),
        75_000
    );
    let journal = reopened.book_journal(&book.id).await.unwrap();
    assert_eq!(journal.len(), 2);
    let movement = journal.iter().find(|row| row.id == first[0]).unwrap();
    let [bank, unallocated] = movement.postings.as_slice() else {
        panic!("Банковское движение должно содержать две проводки");
    };
    assert_eq!(bank.account_id, account.id);
    assert_eq!(bank.side, PostingSide::Credit);
    assert_eq!(bank.amount_minor, 25_000);
    assert_eq!(unallocated.side, PostingSide::Debit);
    assert_eq!(unallocated.amount_minor, 25_000);
}
