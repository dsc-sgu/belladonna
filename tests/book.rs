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

#[tokio::test]
async fn expense_report_reads_postings_and_rejected_transactions_leave_no_trace() {
    use belladonna::application::{ManualTransactionDraft, PostingDraft};

    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true).await.unwrap();
    let book = app.create_book("Дом").await.unwrap();
    let mut ids = Vec::new();
    for (name, kind) in [
        ("Наличные", AccountType::Asset),
        ("Продукты", AccountType::Expense),
    ] {
        ids.push(
            app.configure_account(AccountDraft {
                book_id: book.id.clone(),
                name: name.into(),
                account_type: kind,
                starts_on: "2026-03-01".into(),
                opening_minor: None,
            })
            .await
            .unwrap()
            .id,
        );
    }

    let draft = |credits| ManualTransactionDraft {
        book_id: book.id.clone(),
        accounting_date: "2026-03-28".into(),
        description: "Покупка".into(),
        postings: vec![
            PostingDraft {
                account_id: ids[1].clone(),
                side: PostingSide::Debit,
                amount_minor: 25_000,
            },
            PostingDraft {
                account_id: ids[0].clone(),
                side: PostingSide::Credit,
                amount_minor: credits,
            },
        ],
    };
    assert!(app.create_manual_transaction(draft(24_999)).await.is_err());
    assert!(app.book_journal(&book.id).await.unwrap().is_empty());
    app.create_manual_transaction(draft(25_000)).await.unwrap();
    let march = app
        .get_book_expense_report(&book.id, "2026-03-01", "2026-03-31")
        .await
        .unwrap();
    assert_eq!(march.total_minor, 25_000);
    assert_eq!(march.accounts[0].account_id, ids[1]);
    let april = app
        .get_book_expense_report(&book.id, "2026-04-01", "2026-04-30")
        .await
        .unwrap();
    assert_eq!(april.total_minor, 0);
}
