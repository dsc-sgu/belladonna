use belladonna::application::{AccountDraft, AccountType, Application, PostingSide};

#[tokio::test]
async fn an_opening_balance_is_a_balanced_transaction_after_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true).await.unwrap();
    let book = app.create_book("Дом").await.unwrap();
    let account = app
        .configure_account(AccountDraft {
            book_id: book.id.clone(),
            name: "Наличные".into(),
            account_type: AccountType::Asset,
            starts_on: "2026-03-01".into(),
            opening_minor: Some(100_000),
        })
        .await
        .unwrap();
    drop(app);
    let reopened = Application::open(directory.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .account_balance(&account.id, "2026-03-01")
            .await
            .unwrap(),
        100_000
    );
    assert_eq!(
        reopened
            .account_balance(&account.id, "2026-02-28")
            .await
            .unwrap(),
        0
    );
    let journal = reopened.book_journal(&book.id).await.unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].accounting_date, "2026-03-01");
    assert_eq!(journal[0].postings.len(), 2);
    assert_eq!(journal[0].postings[0].account_id, account.id);
    assert_eq!(journal[0].postings[0].side, PostingSide::Debit);
    assert_eq!(journal[0].postings[0].amount_minor, 100_000);
    assert_eq!(journal[0].postings[1].side, PostingSide::Credit);
    assert_eq!(journal[0].postings[1].amount_minor, 100_000);
}
