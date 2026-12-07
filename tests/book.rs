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

#[tokio::test]
async fn manual_payment_requires_its_funding_and_reserves_the_designated_amount() {
    use belladonna::application::{
        BankAllocationPart, ManualPaymentPostingDraft, PaymentDirection, PaymentDraft,
        PaymentFunding,
    };

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let book = app.create_book("Дом").await.unwrap();
    let account = |name: &str, account_type| AccountDraft {
        book_id: book.id.clone(),
        name: name.into(),
        account_type,
        starts_on: "2026-03-01".into(),
        opening_minor: None,
    };
    let cash = app
        .configure_account(account("Наличные", AccountType::Asset))
        .await
        .unwrap();
    let expense = app
        .configure_account(account("Расходы", AccountType::Expense))
        .await
        .unwrap();
    let payment = app
        .register_payment(PaymentDraft {
            paid_on: "2026-03-11".into(),
            direction: PaymentDirection::Outgoing,
            currency_code: "RUB".into(),
            amount_minor: 50_000,
        })
        .await
        .unwrap();
    let mut draft = ManualPaymentPostingDraft {
        command_id: "manual-cash".into(),
        expected_revision: payment.revision,
        money_account_id: cash.id.clone(),
        parts: vec![BankAllocationPart {
            account_id: expense.id.clone(),
            amount_minor: 40_000,
        }],
    };
    assert!(
        app.post_manual_payment(&book.id, &payment.id, &draft)
            .await
            .is_err()
    );
    let revision = app
        .set_payment_funding(&payment.id, payment.revision, &PaymentFunding::Cash)
        .await
        .unwrap();
    draft.expected_revision = revision;
    draft.money_account_id.clone_from(&expense.id);
    assert!(
        app.post_manual_payment(&book.id, &payment.id, &draft)
            .await
            .is_err()
    );
    draft.money_account_id.clone_from(&cash.id);
    let id = app
        .post_manual_payment(&book.id, &payment.id, &draft)
        .await
        .unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .post_manual_payment(&book.id, &payment.id, &draft)
            .await
            .unwrap(),
        id
    );
    assert_eq!(
        reopened
            .account_balance(&cash.id, "2026-03-11")
            .await
            .unwrap(),
        -50_000
    );
    assert_eq!(
        reopened
            .account_balance(&expense.id, "2026-03-11")
            .await
            .unwrap(),
        40_000
    );
    assert_eq!(
        reopened
            .get_payment(&payment.id)
            .await
            .unwrap()
            .remaining_minor,
        10_000
    );
    assert_eq!(
        reopened.get_payment_funding(&payment.id).await.unwrap(),
        Some(PaymentFunding::Cash)
    );
    assert_eq!(reopened.book_journal(&book.id).await.unwrap().len(), 1);
    assert_manual_payment_limit(&reopened, &payment.id).await;
}

async fn assert_manual_payment_limit(app: &Application, id: &str) {
    use belladonna::application::{
        ObligationDirection, ObligationDraft, RepaymentPart, SettlementDraft,
    };

    let counterparty = app.register_counterparty("Поставщик").await.unwrap();
    let obligation = app
        .register_obligation(ObligationDraft {
            purchase_id: None,
            counterparty_id: counterparty,
            direction: ObligationDirection::Payable,
            currency_code: "RUB".into(),
            amount_minor: 50_000,
        })
        .await
        .unwrap();
    let payment = app.get_payment(id).await.unwrap();
    let draft = SettlementDraft {
        command_id: "one-kopeck-too-many".into(),
        payment_revision: payment.revision,
        parts: vec![RepaymentPart {
            obligation_id: obligation.id,
            obligation_revision: obligation.revision,
            currency_code: Some("RUB".into()),
            amount_minor: 10_001,
        }],
    };
    assert!(matches!(
        app.confirm_settlement(id, draft).await,
        Err(belladonna::Error::AllocationLimit {
            available_minor: 10_000,
            requested_minor: 10_001,
            ..
        })
    ));
}

#[tokio::test]
async fn amended_manual_transaction_can_be_cancelled_in_a_later_period_with_history() {
    use belladonna::application::{
        ManualTransactionChange, ManualTransactionChangeDraft, ManualTransactionDraft,
    };

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let book = app.create_book("Дом").await.unwrap().id;
    let cash = book_account(&app, &book, "Касса", AccountType::Asset).await;
    let expense = book_account(&app, &book, "Продукты", AccountType::Expense).await;
    let initial = app
        .create_manual_transaction(ManualTransactionDraft {
            book_id: book.clone(),
            accounting_date: "2026-03-15".into(),
            description: "Закупка".into(),
            postings: spending(&cash, &expense, 12_000),
        })
        .await
        .unwrap();
    let amendment = ManualTransactionChangeDraft {
        command_id: "amend".into(),
        expected_revision: 1,
        reason: "Исправление суммы".into(),
        change: ManualTransactionChange::Amend {
            accounting_date: "2026-03-15".into(),
            description: "Закупка".into(),
            postings: spending(&cash, &expense, 13_000),
        },
    };
    let amended = app
        .change_manual_transaction(&book, &initial, &amendment)
        .await
        .unwrap();
    let march = app
        .close_accounting_period(&book, "2026-03-01", "2026-03-31")
        .await
        .unwrap();
    let cancellation = ManualTransactionChangeDraft {
        command_id: "cancel".into(),
        expected_revision: 2,
        reason: "Дублирование".into(),
        change: ManualTransactionChange::Cancel {
            accounting_date: "2026-04-04".into(),
        },
    };
    let preview = app
        .preview_manual_transaction_change(&book, &initial, &cancellation)
        .await
        .unwrap();
    assert_eq!(preview.reversal_date, "2026-04-04");
    assert_eq!(preview.reversal_postings[0].amount_minor, 13_000);
    assert_eq!(preview.reversal_postings[0].side, PostingSide::Credit);
    assert_eq!(app.book_journal(&book).await.unwrap().len(), 3);
    let cancelled = app
        .change_manual_transaction(&book, &initial, &cancellation)
        .await
        .unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        cancelled,
        reopened
            .change_manual_transaction(&book, &initial, &cancellation)
            .await
            .unwrap()
    );
    let history = reopened
        .get_manual_transaction_history(&book, &initial)
        .await
        .unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].transaction_id.as_deref(), Some(initial.as_str()));
    assert_eq!(history[1], amended);
    assert_eq!(history[2], cancelled);
    assert!(cancelled.transaction_id.is_none());
    assert_eq!(
        reopened
            .get_book_expense_report(&book, "2026-03-01", "2026-03-31")
            .await
            .unwrap()
            .total_minor,
        13_000
    );
    assert_eq!(
        reopened
            .get_book_expense_report(&book, "2026-04-01", "2026-04-30")
            .await
            .unwrap()
            .total_minor,
        -13_000
    );
    let rates = reopened
        .get_book_savings_rate(
            &book,
            ["2026-03-01", "2026-03-31"],
            ["2026-04-04", "2026-04-04"],
        )
        .await
        .unwrap();
    assert_eq!(rates.base.expense_minor, 13_000);
    assert_eq!(rates.comparison.expense_minor, -13_000);
    reopened
        .reopen_accounting_period(&book, &march)
        .await
        .unwrap();
}

#[tokio::test]
async fn savings_rate_requires_positive_net_income_and_valid_ranges() {
    use belladonna::application::{ManualTransactionDraft, PostingDraft};

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let book = app.create_book("Дом").await.unwrap().id;
    let bank = book_account(&app, &book, "Банк", AccountType::Asset).await;
    let income = app
        .configure_account(AccountDraft {
            book_id: book.clone(),
            name: "Зарплата".into(),
            account_type: AccountType::Income,
            starts_on: "2026-03-01".into(),
            opening_minor: Some(5_000),
        })
        .await
        .unwrap()
        .id;
    for (date, debit, credit) in [
        ("2026-03-01", &bank, &income),
        ("2026-04-01", &bank, &income),
        ("2026-04-02", &income, &bank),
        ("2026-05-01", &income, &bank),
    ] {
        app.create_manual_transaction(ManualTransactionDraft {
            book_id: book.clone(),
            accounting_date: date.into(),
            description: "Расчёт зарплаты".into(),
            postings: vec![
                PostingDraft {
                    account_id: debit.clone(),
                    side: PostingSide::Debit,
                    amount_minor: 1_000,
                },
                PostingDraft {
                    account_id: credit.clone(),
                    side: PostingSide::Credit,
                    amount_minor: 1_000,
                },
            ],
        })
        .await
        .unwrap();
    }
    let base = ["2026-03-01", "2026-03-01"];
    for (comparison, income_minor) in [
        (["2026-03-02", "2026-03-02"], 0), // No income postings.
        (["2026-04-01", "2026-04-30"], 0), // Income postings net to zero.
        (["2026-05-01", "2026-05-31"], -1_000),
    ] {
        let rates = app
            .get_book_savings_rate(&book, base, comparison)
            .await
            .unwrap();
        assert_eq!(rates.base.income_minor, 1_000);
        assert_eq!(rates.comparison.income_minor, income_minor);
        assert!(rates.base.savings_rate.is_some());
        assert!(rates.comparison.savings_rate.is_none());
        assert!(rates.change_pp.is_none());
        assert!(rates.income_contribution_pp.is_none());
    }
    for invalid in [
        ["2026-02-29", "2026-03-01"],
        ["2026-03-01", "2026-3-31"],
        ["2026-03-31", "2026-03-01"],
    ] {
        assert!(
            app.get_book_savings_rate(&book, base, invalid)
                .await
                .is_err()
        );
        assert!(
            app.get_book_savings_rate(&book, invalid, base)
                .await
                .is_err()
        );
    }
}

async fn book_account(
    app: &Application,
    book: &str,
    name: &str,
    account_type: AccountType,
) -> String {
    app.configure_account(AccountDraft {
        book_id: book.into(),
        name: name.into(),
        account_type,
        starts_on: "2026-03-01".into(),
        opening_minor: None,
    })
    .await
    .unwrap()
    .id
}

fn spending(
    cash: &str,
    expense: &str,
    amount_minor: i64,
) -> Vec<belladonna::application::PostingDraft> {
    use belladonna::application::PostingDraft;
    vec![
        PostingDraft {
            account_id: expense.into(),
            side: PostingSide::Debit,
            amount_minor,
        },
        PostingDraft {
            account_id: cash.into(),
            side: PostingSide::Credit,
            amount_minor,
        },
    ]
}

#[tokio::test]
async fn archiving_keeps_purchase_links_and_excludes_inactive_accounts() {
    use belladonna::application::{ObligationDirection, ObligationDraft, PurchaseDraft};

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let book = app.create_book("Дом").await.unwrap().id;
    let empty = book_account(&app, &book, "Не используется", AccountType::Asset).await;
    let funded = app
        .configure_account(AccountDraft {
            book_id: book.clone(),
            name: "Остаток".into(),
            account_type: AccountType::Asset,
            starts_on: "2026-03-01".into(),
            opening_minor: Some(12_000),
        })
        .await
        .unwrap();
    assert!(app.archive_ledger_account(&book, &funded.id).await.is_err());
    app.archive_ledger_account(&book, &empty).await.unwrap();
    let purchase = app
        .record_purchase(PurchaseDraft {
            title: "Товар".into(),
            acquired_on: "2026-03-13".into(),
            amount_minor: 12_000,
            currency_code: Some("RUB".into()),
        })
        .await
        .unwrap();
    let seller = app.register_counterparty("Продавец").await.unwrap();
    let obligation = app
        .register_obligation(ObligationDraft {
            purchase_id: Some(purchase.id.clone()),
            counterparty_id: seller,
            direction: ObligationDirection::Payable,
            currency_code: "RUB".into(),
            amount_minor: 12_000,
        })
        .await
        .unwrap();
    app.archive_purchase(&purchase.id, purchase.revision)
        .await
        .unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    let accounts = reopened.get_ledger_accounts(&book, false).await.unwrap();
    assert!(accounts.iter().all(|account| account.id != empty));
    let accounts = reopened.get_ledger_accounts(&book, true).await.unwrap();
    assert!(
        accounts
            .iter()
            .any(|account| account.id == empty && account.archived_at.is_some())
    );
    assert_eq!(reopened.get_purchase_history().await.unwrap().len(), 0);
    assert_eq!(
        reopened.get_archived_purchases().await.unwrap()[0].id,
        purchase.id
    );
    let linked = reopened
        .get_obligation(&obligation.id)
        .await
        .unwrap()
        .purchase_id
        .unwrap();
    assert_eq!(
        reopened.get_purchase(&linked).await.unwrap().id,
        purchase.id
    );
    assert_eq!(
        reopened
            .account_balance(&funded.id, "2026-03-31")
            .await
            .unwrap(),
        12_000
    );
}
