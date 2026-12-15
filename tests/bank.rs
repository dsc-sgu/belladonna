use belladonna::application::{AccountType, Application, BankManualDecision};

fn statement_file(directory: &std::path::Path) -> std::path::PathBuf {
    write_statement(directory, "20260328", "-250.00")
}

fn write_statement(directory: &std::path::Path, date: &str, amount: &str) -> std::path::PathBuf {
    let path = directory.join("Выписка.ofx");
    let statement = format!(
        concat!(
            "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS>",
            "<CURDEF>RUB\n<BANKACCTFROM><BANKID>fixture-bank\n<ACCTID>42\n<ACCTTYPE>CHECKING\n",
            "</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT\n<DTPOSTED>{}183000[3:MSK]\n",
            "<TRNAMT>{}\n<FITID>op-42\n<NAME>Магазин\n</STMTTRN></BANKTRANLIST>",
            "</STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>",
        ),
        date, amount
    );
    std::fs::write(&path, statement).unwrap();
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

#[tokio::test]
async fn bank_payment_shares_its_limit_between_settlement_and_direct_allocation() {
    use belladonna::application::{
        BankAllocationDraft, BankAllocationPart, ObligationDirection, ObligationDraft,
        RepaymentPart, SettlementDraft, SettlementRecognitionDraft, SettlementRecognitionPart,
    };

    let (dir, app, book, bank, entry, transaction) = posted_payment().await;
    let source = app
        .get_transaction_sources(&book, &transaction)
        .await
        .unwrap()
        .remove(0);
    let reconciled_at = app
        .reconcile_bank_posting(&book, &source.posting_id, &entry)
        .await
        .unwrap();
    let payments = app.get_payments().await.unwrap();
    assert_eq!(payments.len(), 1);
    let payment = &payments[0];
    assert_eq!(payment.remaining_minor, 25_000);
    let target = ledger_account(&app, &book, "Услуги", AccountType::Expense).await;
    let counterparty = app.register_counterparty("Поставщик").await.unwrap();
    let debt = app
        .register_obligation(ObligationDraft {
            purchase_id: None,
            counterparty_id: counterparty,
            direction: ObligationDirection::Payable,
            currency_code: "RUB".into(),
            amount_minor: 10_000,
        })
        .await
        .unwrap();
    let settlement = SettlementDraft {
        command_id: "settle-from-statement".into(),
        payment_revision: payment.revision,
        parts: vec![RepaymentPart {
            obligation_id: debt.id,
            obligation_revision: debt.revision,
            amount_minor: 10_000,
            currency_code: None,
        }],
    };
    let recognition = SettlementRecognitionDraft {
        book_id: book.clone(),
        classifications: vec![SettlementRecognitionPart {
            part_index: 0,
            account_id: target.clone(),
            amount_minor: 10_000,
        }],
    };
    let settled = app
        .confirm_settlement_with_recognition(&payment.id, &settlement, &recognition)
        .await
        .unwrap();
    assert_eq!(settled.settlement.remaining_payment_minor, 15_000);
    let mut allocation = BankAllocationDraft {
        command_id: "allocate-statement-remainder".into(),
        expected_revision: 0,
        confirmed_on: "2026-03-28".into(),
        parts: vec![BankAllocationPart {
            account_id: target,
            amount_minor: 15_001,
        }],
    };
    assert!(
        app.confirm_bank_allocation(&book, &entry, &allocation)
            .await
            .is_err()
    );
    allocation.parts[0].amount_minor = 15_000;
    let allocated = app
        .confirm_bank_allocation(&book, &entry, &allocation)
        .await
        .unwrap();
    assert_eq!(allocated.unallocated_minor, 0);
    app.sync_run().await.unwrap();

    let reopened = Application::open(dir.path(), false).await.unwrap();
    let payments = reopened.get_payments().await.unwrap();
    assert_eq!(payments.len(), 1);
    assert_eq!(payments[0].id, payment.id);
    assert_eq!(payments[0].remaining_minor, 0);
    let sources = reopened
        .get_transaction_sources(&book, &transaction)
        .await
        .unwrap();
    assert_eq!(sources[0].posting_id, source.posting_id);
    assert_eq!(sources[0].reconciled_at, Some(reconciled_at));
    let recognition_sources = reopened
        .get_transaction_sources(&book, &settled.transaction_ids[0])
        .await
        .unwrap();
    assert_eq!(recognition_sources[0].posting_id, source.posting_id);
    assert_eq!(
        reopened.account_balance(&bank, "2026-03-28").await.unwrap(),
        75_000
    );
    let report = reopened
        .get_book_expense_report(&book, "2026-03-01", "2026-03-31")
        .await
        .unwrap();
    assert_eq!(report.total_minor, 25_000);
}

#[rstest::rstest]
#[case("-200.00", 120_000)]
#[case("200.00", 80_000)]
#[tokio::test]
async fn extending_accounting_history_preserves_the_balance_at_the_old_boundary(
    #[case] amount: &str,
    #[case] new_opening: i64,
) {
    use belladonna::Error;
    use belladonna::application::{AccountDraft, AccountType, ExtendAccountHistoryDraft};

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = write_statement(dir.path(), "20260215", amount);
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    app.sync_run().await.unwrap();
    let entry = app.list_bank_entries().await.unwrap().pop().unwrap();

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
    app.map_bank_account(&book.id, &entry.bank_account_id, &account.id)
        .await
        .unwrap();
    let draft = ExtendAccountHistoryDraft {
        command_id: "extend-bank-to-february".into(),
        expected_starts_on: "2026-03-01".into(),
        starts_on: "2026-02-01".into(),
        bank_entry_ids: vec![entry.id],
    };
    let january = app
        .close_accounting_period(&book.id, "2026-01-01", "2026-01-31")
        .await
        .unwrap();
    let preview = app
        .preview_account_history_extension(&account.id, &draft)
        .await
        .unwrap();
    assert_eq!(preview.new_opening_minor, new_opening);
    assert_eq!(preview.previous_opening_minor, 100_000);
    assert_eq!(app.book_journal(&book.id).await.unwrap().len(), 1);
    let february = app
        .close_accounting_period(&book.id, "2026-02-01", "2026-02-28")
        .await
        .unwrap();
    assert!(matches!(
        app.extend_account_history(&account.id, &draft).await,
        Err(Error::ClosedPeriods(ids)) if ids == vec![february.clone()] && !ids.contains(&january)
    ));
    assert_eq!(app.book_journal(&book.id).await.unwrap().len(), 1);
    app.reopen_accounting_period(&book.id, &february)
        .await
        .unwrap();
    let outcome = app
        .extend_account_history(&account.id, &draft)
        .await
        .unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        outcome,
        reopened
            .extend_account_history(&account.id, &draft)
            .await
            .unwrap()
    );
    assert_eq!(
        reopened
            .account_balance(&account.id, "2026-02-01")
            .await
            .unwrap(),
        new_opening
    );
    assert_eq!(
        reopened
            .account_balance(&account.id, "2026-03-01")
            .await
            .unwrap(),
        100_000
    );
    let journal = reopened.book_journal(&book.id).await.unwrap();
    assert_eq!(
        journal
            .iter()
            .filter(|row| row.transaction_kind == "bank_movement")
            .count(),
        1
    );
    assert!(
        journal
            .iter()
            .any(|row| Some(&row.id) == account.opening_transaction_id.as_ref())
    );
}

#[tokio::test]
async fn reconciliation_retains_its_posting_and_source_after_reopening_and_resyncing() {
    use belladonna::application::{AccountDraft, AccountType};

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = statement_file(dir.path());
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    app.sync_run().await.unwrap();
    let entry = app.list_bank_entries().await.unwrap().pop().unwrap();

    let other_statement = std::fs::read_to_string(&path)
        .unwrap()
        .replace("<ACCTID>42", "<ACCTID>43")
        .replace("<TRNAMT>-250.00", "<TRNAMT>-260.00");
    std::fs::write(&path, other_statement).unwrap();
    app.sync_run().await.unwrap();
    let other = app
        .list_bank_entries()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.bank_account_id != entry.bank_account_id)
        .unwrap();

    let book = app.create_book("Дом").await.unwrap();
    let account = app
        .configure_account(AccountDraft {
            book_id: book.id.clone(),
            name: "Банк".into(),
            account_type: AccountType::Asset,
            starts_on: "2026-03-01".into(),
            opening_minor: Some(0),
        })
        .await
        .unwrap();
    assert!(account.opening_transaction_id.is_none());
    assert!(app.book_journal(&book.id).await.unwrap().is_empty());
    app.map_bank_account(&book.id, &entry.bank_account_id, &account.id)
        .await
        .unwrap();
    let tx = app
        .post_saved_bank_entries(&book.id, std::slice::from_ref(&entry.id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    let sources = app.get_transaction_sources(&book.id, &tx).await.unwrap();
    let posting = &sources[0].posting_id;
    assert_eq!(sources[0].entry, entry);
    assert_eq!(sources[0].reconciled_at, None);
    assert!(
        app.reconcile_bank_posting(&book.id, posting, &other.id)
            .await
            .is_err()
    );
    let at = app
        .reconcile_bank_posting(&book.id, posting, &entry.id)
        .await
        .unwrap();
    drop(app);
    let reopened = Application::open(dir.path(), false).await.unwrap();
    reopened.sync_run().await.unwrap();
    assert!(
        reopened
            .reconcile_bank_posting(&book.id, posting, &other.id)
            .await
            .is_err()
    );
    assert_eq!(
        reopened
            .reconcile_bank_posting(&book.id, posting, &entry.id)
            .await
            .unwrap(),
        at
    );
    let after = reopened
        .get_transaction_sources(&book.id, &tx)
        .await
        .unwrap();
    assert_eq!(&after[0].posting_id, posting);
    assert_eq!(after[0].reconciled_at, Some(at));
    assert_eq!(after[0].entry, entry);
    assert_eq!(
        reopened
            .account_balance(&account.id, "2026-03-28")
            .await
            .unwrap(),
        -25_000
    );
    assert_eq!(reopened.book_journal(&book.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn card_lifecycle_keeps_the_historical_assignment() {
    use belladonna::application::{BankCardDraft, BankCardOrigin, BankCardStatus};

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = statement_file(dir.path());
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    app.sync_run().await.unwrap();
    let entry = app.list_bank_entries().await.unwrap().pop().unwrap();
    assert!(entry.bank_card_id.is_none());
    let draft = |name: &str, month: &str| BankCardDraft {
        display_name: Some(name.into()),
        last_four: Some("0042".into()),
        expires_in_month: Some(month.into()),
    };
    let original = app
        .create_bank_card(&entry.bank_account_id, draft("Старая", "2024-01"))
        .await
        .unwrap();
    assert_eq!(original.status, BankCardStatus::Active);
    app.assign_bank_entry_card(&entry.id, &original.id)
        .await
        .unwrap();
    let renewed = app
        .update_bank_card(&original.id, draft("Продлена", "2030-01"))
        .await
        .unwrap();
    assert_eq!(original.id, renewed.id);
    let replacement = app
        .replace_bank_card(&original.id, draft("Новая", "2031-02"))
        .await
        .unwrap();
    assert_ne!(replacement.id, original.id);
    assert_eq!(replacement.last_four, renewed.last_four);
    app.close_bank_card(&original.id).await.unwrap();

    let other_statement = std::fs::read_to_string(&path)
        .unwrap()
        .replace("<ACCTID>42", "<ACCTID>43");
    std::fs::write(&path, other_statement).unwrap();
    app.sync_run().await.unwrap();
    let other = app
        .list_bank_entries()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.bank_account_id != entry.bank_account_id)
        .unwrap();
    let foreign = app
        .create_bank_card(&other.bank_account_id, draft("Другой счёт", "2031-02"))
        .await
        .unwrap();
    assert!(
        app.assign_bank_entry_card(&entry.id, &foreign.id)
            .await
            .is_err()
    );
    statement_file(dir.path());

    let reopened = Application::open(dir.path(), false).await.unwrap();
    reopened.sync_run().await.unwrap();
    let cards = reopened
        .list_bank_cards(&entry.bank_account_id)
        .await
        .unwrap();
    assert_eq!(cards.len(), 2);
    let historical = cards.iter().find(|card| card.id == original.id).unwrap();
    assert_eq!(historical.status, BankCardStatus::Closed);
    assert_eq!(historical.expires_in_month.as_deref(), Some("2030-01"));
    assert_eq!(
        replacement.replaces_card_id.as_deref(),
        Some(original.id.as_str())
    );
    let entries = reopened.list_bank_entries().await.unwrap();
    let assigned = entries.iter().find(|row| row.id == entry.id).unwrap();
    assert_eq!(assigned.bank_card_id.as_deref(), Some(original.id.as_str()));
    assert_eq!(assigned.card_origin, Some(BankCardOrigin::Manual));
}

#[rstest::rstest]
#[case(AccountType::Expense, 25_000)]
#[case(AccountType::Asset, 0)]
#[case(AccountType::Liability, 0)]
#[tokio::test]
async fn cash_basis_uses_payment_date_and_keeps_reconciled_posting(
    #[case] account_type: AccountType,
    #[case] expected_expense: i64,
) {
    use belladonna::application::{BankAllocationDraft, BankAllocationPart};

    let (dir, app, book, bank, entry, payment) = posted_payment().await;
    let sources = app.get_transaction_sources(&book, &payment).await.unwrap();
    let posting = &sources[0].posting_id;
    let at = app
        .reconcile_bank_posting(&book, posting, &entry)
        .await
        .unwrap();
    let target = ledger_account(&app, &book, "Назначение", account_type).await;
    let draft = BankAllocationDraft {
        command_id: "confirmation-in-april".into(),
        expected_revision: 0,
        confirmed_on: "2026-04-03".into(),
        parts: vec![BankAllocationPart {
            account_id: target,
            amount_minor: 25_000,
        }],
    };
    let confirmed = app
        .confirm_bank_allocation(&book, &entry, &draft)
        .await
        .unwrap();
    assert_eq!(confirmed.accounting_date, "2026-03-28");
    assert_eq!(confirmed.confirmed_on, "2026-04-03");
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .confirm_bank_allocation(&book, &entry, &draft)
            .await
            .unwrap(),
        confirmed
    );
    assert_eq!(
        reopened
            .get_book_expense_report(&book, "2026-03-01", "2026-03-31")
            .await
            .unwrap()
            .total_minor,
        expected_expense
    );
    assert_eq!(
        reopened
            .get_book_expense_report(&book, "2026-04-01", "2026-04-30")
            .await
            .unwrap()
            .total_minor,
        0
    );
    assert_eq!(
        reopened.account_balance(&bank, "2026-04-03").await.unwrap(),
        75_000
    );
    let unchanged = reopened
        .get_transaction_sources(&book, &payment)
        .await
        .unwrap();
    assert_eq!(&unchanged[0].posting_id, posting);
    assert_eq!(unchanged[0].reconciled_at, Some(at));
    let journal = reopened.book_journal(&book).await.unwrap();
    assert_eq!(
        journal
            .iter()
            .filter(|row| row.transaction_kind == "bank_movement")
            .count(),
        1
    );
    assert_eq!(
        journal
            .iter()
            .filter(|row| row.transaction_kind == "allocation")
            .count(),
        1
    );
}

async fn posted_payment() -> (
    tempfile::TempDir,
    Application,
    String,
    String,
    String,
    String,
) {
    use belladonna::application::AccountDraft;

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = statement_file(dir.path());
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    app.sync_run().await.unwrap();
    let entry = app.list_bank_entries().await.unwrap().pop().unwrap();
    let book = app.create_book("Дом").await.unwrap().id;
    let bank = app
        .configure_account(AccountDraft {
            book_id: book.clone(),
            name: "Банк".into(),
            account_type: AccountType::Asset,
            starts_on: "2026-03-01".into(),
            opening_minor: Some(100_000),
        })
        .await
        .unwrap()
        .id;
    app.map_bank_account(&book, &entry.bank_account_id, &bank)
        .await
        .unwrap();
    let payment = app
        .post_saved_bank_entries(&book, std::slice::from_ref(&entry.id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    (dir, app, book, bank, entry.id, payment)
}

async fn ledger_account(
    app: &Application,
    book: &str,
    name: &str,
    account_type: AccountType,
) -> String {
    app.configure_account(belladonna::application::AccountDraft {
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

#[tokio::test]
async fn revising_a_bank_allocation_posts_only_the_difference_in_an_open_period() {
    use belladonna::Error;
    use belladonna::application::PostingSide;

    let (dir, app, book, _, entry, _) = posted_payment().await;
    let food = ledger_account(&app, &book, "Еда", AccountType::Expense).await;
    let home = ledger_account(&app, &book, "Дом", AccountType::Expense).await;
    let initial = allocation_draft("classify", 0, &[(&food, 25_000)]);
    app.confirm_bank_allocation(&book, &entry, &initial)
        .await
        .unwrap();
    let revision = allocation_draft("revise", 1, &[(&food, 20_000), (&home, 5_000)]);
    let competing = allocation_draft("competing", 1, &[(&food, 20_000), (&home, 5_000)]);

    let period = app
        .close_accounting_period(&book, "2026-03-01", "2026-03-31")
        .await
        .unwrap();
    assert!(
        matches!(app.confirm_bank_allocation(&book, &entry, &revision).await,
        Err(Error::ClosedPeriods(ids)) if ids == vec![period.clone()])
    );
    assert_eq!(app.book_journal(&book).await.unwrap().len(), 3);
    app.reopen_accounting_period(&book, &period).await.unwrap();
    let other = Application::open(dir.path(), false).await.unwrap();
    let (a, b) = tokio::join!(
        app.confirm_bank_allocation(&book, &entry, &revision),
        other.confirm_bank_allocation(&book, &entry, &competing)
    );
    let (success, failure) = if a.is_ok() { (a, b) } else { (b, a) };
    let revised = success.unwrap();
    assert!(matches!(
        failure,
        Err(Error::RevisionConflict {
            expected_revision: 1,
            current_revision: 2,
            ..
        })
    ));
    let journal = other.book_journal(&book).await.unwrap();
    let adjustment = journal
        .iter()
        .find(|row| row.transaction_kind == "allocation_adjustment")
        .unwrap();
    assert_eq!(
        revised.transaction_id.as_deref(),
        Some(adjustment.id.as_str())
    );
    assert_eq!(adjustment.postings.len(), 2);
    for posting in &adjustment.postings {
        assert_eq!(posting.amount_minor, 5_000);
        if posting.account_id == food {
            assert_eq!(posting.side, PostingSide::Credit);
        } else {
            assert_eq!(posting.account_id, home);
            assert_eq!(posting.side, PostingSide::Debit);
        }
    }
    let unchanged = allocation_draft("confirm-no-delta", 2, &[(&food, 20_000), (&home, 5_000)]);
    let unchanged = other
        .confirm_bank_allocation(&book, &entry, &unchanged)
        .await
        .unwrap();
    assert_eq!(unchanged.transaction_id, None);
    assert_eq!(unchanged.revision, 3);
    assert_eq!(other.book_journal(&book).await.unwrap().len(), 4);
    let history = other
        .get_bank_allocation_history(&book, &entry)
        .await
        .unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].parts[0].amount_minor, 25_000);
    assert_eq!(history[2].parts, history[1].parts);
}

fn allocation_draft(
    command: &str,
    expected_revision: i64,
    parts: &[(&str, i64)],
) -> belladonna::application::BankAllocationDraft {
    use belladonna::application::{BankAllocationDraft, BankAllocationPart};
    BankAllocationDraft {
        command_id: command.into(),
        expected_revision,
        confirmed_on: "2026-04-04".into(),
        parts: parts
            .iter()
            .map(|(account, amount)| BankAllocationPart {
                account_id: (*account).into(),
                amount_minor: *amount,
            })
            .collect(),
    }
}

#[tokio::test]
async fn refund_keeps_fiscal_document_and_purchase_as_transaction_sources() {
    use belladonna::application::{BankRefundDraft, PurchaseDraft};

    let (dir, app, book, _, _, _) = posted_payment().await;
    let expense = ledger_account(&app, &book, "Возвраты", AccountType::Expense).await;
    let entry =
        import_additional_entry(&app, dir.path(), "20260415", "50.00", "documented-refund").await;
    app.post_saved_bank_entries(&book, std::slice::from_ref(&entry))
        .await
        .unwrap();
    let archive_source = app.add_archive("Архив", "refund-fixture").await.unwrap();
    let path = dir.path().join("refund.json");
    std::fs::write(
        &path,
        r#"{
        "version": 1,
        "receipts": {"refund": {"createdDate": "2026-04-15T12:00:00", "totalSum": "60.00"}},
        "fiscalData": {"refund": {"operationType": 2, "ecashTotalSum": "40.00",
            "items": [{"name": "Возврат покупки", "sum": 6000}]}}
    }"#,
    )
    .unwrap();
    app.import_archive(&archive_source, &path).await.unwrap();
    let document = app
        .get_expense_report(None, None)
        .await
        .unwrap()
        .expenses
        .remove(0)
        .receipt_id
        .unwrap();
    let purchase = app
        .record_purchase(PurchaseDraft {
            title: "Покупка".into(),
            acquired_on: "2026-03-28".into(),
            amount_minor: 10_000,
            currency_code: Some("RUB".into()),
        })
        .await
        .unwrap();
    let mut draft = BankRefundDraft {
        command_id: "documented-refund".into(),
        original_bank_entry_id: None,
        refund_document_id: Some(document.clone()),
        original_purchase_id: Some(purchase.id.clone()),
        parts: allocation_draft("fixture", 0, &[(&expense, 4_001)]).parts,
    };
    assert!(
        app.preview_bank_refund(&book, &entry, &draft)
            .await
            .is_err()
    );
    draft.parts[0].amount_minor = 4_000;
    let preview = app
        .preview_bank_refund(&book, &entry, &draft)
        .await
        .unwrap();
    assert_eq!(
        preview.refund_document_id.as_deref(),
        Some(document.as_str())
    );
    assert_eq!(preview.remaining_minor, 1_000);
    let transaction = app
        .confirm_bank_refund(&book, &entry, &draft)
        .await
        .unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    let sources = reopened
        .get_transaction_sources(&book, &transaction)
        .await
        .unwrap();
    assert_eq!(
        sources[0].refund_document_id.as_deref(),
        Some(document.as_str())
    );
    assert_eq!(
        sources[0].original_purchase_id.as_deref(),
        Some(purchase.id.as_str())
    );
    assert_eq!(sources[0].entry.id, entry);
}

#[rstest::rstest]
#[case::exact(false, false)]
#[case::ambiguous_separate(true, false)]
#[case::ambiguous_link(true, true)]
#[tokio::test]
async fn late_statement_keeps_the_registered_payment_and_its_money_posting(
    #[case] ambiguous: bool,
    #[case] link: bool,
) {
    use belladonna::application::{
        ManualPaymentPostingDraft, PaymentDirection, PaymentDraft, PaymentFunding,
    };

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = write_statement(dir.path(), "20260327", "1.00");
    let connection = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[connection]).await.unwrap();
    app.sync_run().await.unwrap();
    let earlier = app.list_bank_entries().await.unwrap().remove(0);
    let book = app.create_book("Дом").await.unwrap().id;
    let bank = ledger_account(&app, &book, "Банк", AccountType::Asset).await;
    app.map_bank_account(&book, &earlier.bank_account_id, &bank)
        .await
        .unwrap();
    let manual = app
        .register_payment(PaymentDraft {
            paid_on: "2026-03-28".into(),
            direction: PaymentDirection::Outgoing,
            currency_code: "RUB".into(),
            amount_minor: 12_000,
        })
        .await
        .unwrap();
    let revision = app
        .set_payment_funding(
            &manual.id,
            manual.revision,
            &PaymentFunding::Bank {
                bank_account_id: earlier.bank_account_id,
            },
        )
        .await
        .unwrap();
    let transaction = app
        .post_manual_payment(
            &book,
            &manual.id,
            &ManualPaymentPostingDraft {
                command_id: "manual-bank-payment".into(),
                expected_revision: revision,
                money_account_id: bank,
                parts: vec![],
            },
        )
        .await
        .unwrap();
    let journal = app.book_journal(&book).await.unwrap();
    let posting = journal
        .iter()
        .find(|row| row.id == transaction)
        .unwrap()
        .postings[0]
        .id
        .clone();
    write_statement(dir.path(), "20260328", "-120.00");
    let mut late = std::fs::read_to_string(&path)
        .unwrap()
        .replace("<FITID>op-42", "<FITID>later");
    if ambiguous {
        let (_, movement) = late.split_once("<STMTTRN>").unwrap();
        let (movement, _) = movement.split_once("</STMTTRN>").unwrap();
        let duplicate = format!(
            "<STMTTRN>{}</STMTTRN>",
            movement.replace("<FITID>later", "<FITID>another")
        );
        late = late.replace("</BANKTRANLIST>", &format!("{duplicate}</BANKTRANLIST>"));
    }
    std::fs::write(&path, late).unwrap();
    app.sync_run().await.unwrap();
    app.sync_run().await.unwrap();

    let reopened = Application::open(dir.path(), false).await.unwrap();
    let entry = reopened
        .list_bank_entries()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.external_key == "later")
        .unwrap();
    let payments = reopened.get_payments().await.unwrap();
    let payment = payments.iter().find(|row| row.id == manual.id).unwrap();
    if ambiguous {
        assert_eq!(payments.len(), 4);
        assert_eq!(payment.bank_entry_id, None);
        if link {
            confirm_ambiguous_registered_match(&reopened, &book, &entry.id, &transaction).await;
        } else {
            check_ambiguous_registered_payment(&reopened, &book, &entry.id, &transaction).await;
        }
        return;
    }
    assert_eq!(payments.len(), 2);
    assert_eq!(payment.bank_entry_id.as_deref(), Some(entry.id.as_str()));
    assert!(payment.revision > revision + 1);
    let sources = reopened
        .get_transaction_sources(&book, &transaction)
        .await
        .unwrap();
    assert_eq!(sources[0].posting_id, posting);
    assert_eq!(sources[0].entry.id, entry.id);
    assert_eq!(
        reopened
            .post_saved_bank_entries(&book, &[entry.id])
            .await
            .unwrap(),
        [transaction]
    );
    assert_eq!(
        reopened.book_journal(&book).await.unwrap().len(),
        journal.len()
    );
}

async fn confirm_ambiguous_registered_match(
    app: &Application,
    book: &str,
    entry: &str,
    transaction: &str,
) {
    use belladonna::application::{BankPaymentReviewDecision, BankPaymentReviewDraft};

    let candidate = app
        .list_bank_manual_matches(book, entry)
        .await
        .unwrap()
        .remove(0);
    let manual_payment = candidate.manual_payment_id.unwrap();
    let former_bank_payment = app
        .get_payments()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.bank_entry_id.as_deref() == Some(entry))
        .unwrap();
    let revision = candidate.manual_payment_revision.unwrap();
    let mut draft = BankPaymentReviewDraft {
        command_id: "resolve-ambiguous-exact".into(),
        manual_payment_revision: revision - 1,
        bank_payment_revision: candidate.bank_payment_revision.unwrap(),
        decision: BankPaymentReviewDecision::Link,
    };
    assert!(matches!(
        app.confirm_bank_payment_review(book, entry, transaction, &draft)
            .await,
        Err(belladonna::Error::RevisionConflict { .. })
    ));
    draft.manual_payment_revision = revision;
    for _ in 0..2 {
        let result = app
            .confirm_bank_payment_review(book, entry, transaction, &draft)
            .await
            .unwrap();
        assert_eq!(result.as_deref(), Some(transaction));
    }
    assert_eq!(
        app.get_payment(&former_bank_payment.id).await.unwrap().id,
        manual_payment
    );
    assert_eq!(app.get_payments().await.unwrap().len(), 3);
    assert_eq!(
        app.post_saved_bank_entries(book, &[entry.into()])
            .await
            .unwrap(),
        [transaction]
    );
    let sources = app
        .get_transaction_sources(book, transaction)
        .await
        .unwrap();
    assert_eq!(sources[0].entry.id, entry);
    app.sync_run().await.unwrap();
    assert_eq!(app.get_payments().await.unwrap().len(), 3);
}

async fn check_ambiguous_registered_payment(
    app: &Application,
    book: &str,
    entry: &str,
    transaction: &str,
) {
    let candidates = app.list_bank_manual_matches(book, entry).await.unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].manual_transaction_id, transaction);
    assert!(
        app.post_saved_bank_entries(book, &[entry.into()])
            .await
            .is_err()
    );
    app.confirm_bank_manual_match(book, entry, transaction, BankManualDecision::Separate)
        .await
        .unwrap();
    assert!(
        app.post_saved_bank_entries(book, &[entry.into()])
            .await
            .is_ok()
    );
}

#[rstest::rstest]
#[case("-120.00", 12_000, None)]
#[case("-125.00", 12_500, Some(BankManualDecision::Correct))]
#[case("-125.00", 12_000, Some(BankManualDecision::Separate))]
#[tokio::test]
async fn late_statement_reuses_or_corrects_a_manual_payment(
    #[case] amount: &str,
    #[case] expected: i64,
    #[case] decision: Option<BankManualDecision>,
) {
    use belladonna::application::{ManualTransactionDraft, PostingDraft, PostingSide};

    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = write_statement(dir.path(), "20260327", "1.00");
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    app.sync_run().await.unwrap();
    let book = app.create_book("Дом").await.unwrap().id;
    let bank = ledger_account(&app, &book, "Банк", AccountType::Asset).await;
    let expense = ledger_account(&app, &book, "Транспорт", AccountType::Expense).await;
    let earlier_entry = app.list_bank_entries().await.unwrap().pop().unwrap();
    app.map_bank_account(&book, &earlier_entry.bank_account_id, &bank)
        .await
        .unwrap();
    let manual = app
        .create_manual_transaction(ManualTransactionDraft {
            book_id: book.clone(),
            accounting_date: "2026-03-28".into(),
            description: "Такси".into(),
            postings: vec![
                PostingDraft {
                    account_id: expense,
                    side: PostingSide::Debit,
                    amount_minor: 12_000,
                },
                PostingDraft {
                    account_id: bank.clone(),
                    side: PostingSide::Credit,
                    amount_minor: 12_000,
                },
            ],
        })
        .await
        .unwrap();
    write_statement(dir.path(), "20260328", amount);
    let next = std::fs::read_to_string(&path)
        .unwrap()
        .replace("<FITID>op-42", "<FITID>later");
    std::fs::write(&path, next).unwrap();
    app.sync_run().await.unwrap();
    let entry = app
        .list_bank_entries()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.external_key == "later")
        .unwrap();

    let result = if let Some(decision) = decision {
        let pending = app
            .list_bank_manual_matches(&book, &entry.id)
            .await
            .unwrap();
        assert_eq!(pending.len(), 1);
        assert!(
            app.post_saved_bank_entries(&book, std::slice::from_ref(&entry.id))
                .await
                .is_err()
        );
        let candidate = app
            .preview_bank_manual_match(&book, &entry.id, &manual)
            .await
            .unwrap();
        assert_eq!(candidate.manual_signed_minor, -12_000);
        assert_eq!(candidate.statement_signed_minor, -12_500);
        let empty = app.get_transaction_sources(&book, &manual).await.unwrap();
        assert_eq!(empty.len(), 0);
        let corrected = app
            .confirm_bank_manual_match(&book, &entry.id, &manual, decision)
            .await
            .unwrap();
        if let Some(corrected) = corrected {
            let origins = app
                .get_transaction_sources(&book, &corrected)
                .await
                .unwrap();
            assert_eq!(
                origins[0].original_manual_transaction_id.as_deref(),
                Some(manual.as_str())
            );
            corrected
        } else {
            assert_eq!(
                app.preview_bank_manual_match(&book, &entry.id, &manual)
                    .await
                    .unwrap()
                    .decision,
                Some(decision)
            );
            app.post_saved_bank_entries(&book, std::slice::from_ref(&entry.id))
                .await
                .unwrap()
                .pop()
                .unwrap()
        }
    } else {
        let sources = app.get_transaction_sources(&book, &manual).await.unwrap();
        assert_eq!(sources[0].entry.id, entry.id);
        manual.clone()
    };
    let reopened = Application::open(dir.path(), false).await.unwrap();
    reopened.sync_run().await.unwrap();
    assert_eq!(
        reopened
            .post_saved_bank_entries(&book, &[entry.id])
            .await
            .unwrap(),
        [result]
    );
    let bank_outflow = if decision == Some(BankManualDecision::Separate) {
        24_500
    } else {
        expected
    };
    assert_eq!(
        reopened.account_balance(&bank, "2026-03-31").await.unwrap(),
        -bank_outflow
    );
    assert_eq!(
        reopened
            .get_book_expense_report(&book, "2026-03-01", "2026-03-31")
            .await
            .unwrap()
            .total_minor,
        expected
    );
}

#[tokio::test]
async fn bank_refund_reduces_the_original_accounts_in_the_credit_month() {
    use belladonna::application::BankRefundDraft;

    let (dir, app, book, bank, entry, payment) = posted_payment().await;
    let food = ledger_account(&app, &book, "Еда", AccountType::Expense).await;
    let home = ledger_account(&app, &book, "Дом", AccountType::Expense).await;
    let initial = allocation_draft("march-purchase", 0, &[(&food, 15_000), (&home, 10_000)]);
    app.confirm_bank_allocation(&book, &entry, &initial)
        .await
        .unwrap();
    let bank_entry = import_additional_entry(&app, dir.path(), "20260415", "50.00", "refund").await;
    let receipt_tx = app
        .post_saved_bank_entries(&book, std::slice::from_ref(&bank_entry))
        .await
        .unwrap()
        .pop()
        .unwrap();
    let mut draft = BankRefundDraft {
        command_id: "april-refund".into(),
        original_bank_entry_id: Some(entry.clone()),
        refund_document_id: None,
        original_purchase_id: None,
        parts: allocation_draft("fixture", 0, &[(&food, 3_000), (&home, 2_001)]).parts,
    };
    assert!(
        app.confirm_bank_refund(&book, &bank_entry, &draft)
            .await
            .is_err()
    );
    let april = app
        .close_accounting_period(&book, "2026-04-01", "2026-04-30")
        .await
        .unwrap();
    draft.parts[1].amount_minor = 2_000;
    let preview = app
        .preview_bank_refund(&book, &bank_entry, &draft)
        .await
        .unwrap();
    assert_eq!(preview.remaining_minor, 0);
    assert_eq!(preview.closed_period_ids, std::slice::from_ref(&april));

    assert!(
        matches!(app.confirm_bank_refund(&book, &bank_entry, &draft).await,
        Err(belladonna::Error::ClosedPeriods(ids)) if ids == vec![april.clone()])
    );
    app.reopen_accounting_period(&book, &april).await.unwrap();
    let refund = app
        .confirm_bank_refund(&book, &bank_entry, &draft)
        .await
        .unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        refund,
        reopened
            .confirm_bank_refund(&book, &bank_entry, &draft)
            .await
            .unwrap()
    );
    let march = reopened
        .get_book_expense_report(&book, "2026-03-01", "2026-03-31")
        .await
        .unwrap();
    let april = reopened
        .get_book_expense_report(&book, "2026-04-01", "2026-04-30")
        .await
        .unwrap();
    assert_eq!(march.total_minor, 25_000);
    assert_eq!(april.total_minor, -5_000);
    let amounts: std::collections::BTreeMap<_, _> = april
        .accounts
        .into_iter()
        .map(|line| (line.account_id, line.amount_minor))
        .collect();
    assert_eq!(amounts[&food], -3_000);
    assert_eq!(amounts[&home], -2_000);
    let removing_basis = allocation_draft("remove-refunded-account", 1, &[(&food, 25_000)]);
    assert!(
        reopened
            .confirm_bank_allocation(&book, &entry, &removing_basis)
            .await
            .is_err()
    );
    assert_eq!(
        reopened.account_balance(&bank, "2026-04-30").await.unwrap(),
        80_000
    );
    let sources = reopened
        .get_transaction_sources(&book, &payment)
        .await
        .unwrap();
    assert_eq!(sources[0].entry.id, entry);
    assert_eq!(
        reopened
            .get_transaction_sources(&book, &receipt_tx)
            .await
            .unwrap()[0]
            .entry
            .id,
        bank_entry
    );
}

async fn import_additional_entry(
    app: &Application,
    dir: &std::path::Path,
    date: &str,
    amount: &str,
    key: &str,
) -> String {
    let path = write_statement(dir, date, amount);
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("<FITID>op-42", &format!("<FITID>{key}"));
    std::fs::write(&path, text).unwrap();
    app.sync_run().await.unwrap();
    app.list_bank_entries()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.external_key == key)
        .unwrap()
        .id
}

#[tokio::test]
async fn own_transfer_carries_principal_until_the_other_statement_arrives() {
    use belladonna::application::{BankAllocationPart, OwnTransferDraft};
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = write_statement(dir.path(), "20260327", "-310.00");
    let source = app.add_ofx_connection("Выписка", &path).await.unwrap();
    app.set_selected_connections(&[source]).await.unwrap();
    app.sync_run().await.unwrap();
    let outgoing = app.list_bank_entries().await.unwrap().pop().unwrap();

    let book = app.create_book("Дом").await.unwrap().id;
    let from = ledger_account(&app, &book, "Банк 1", AccountType::Asset).await;
    let to = ledger_account(&app, &book, "Банк 2", AccountType::Asset).await;
    let expense = ledger_account(&app, &book, "Комиссия", AccountType::Expense).await;
    app.map_bank_account(&book, &outgoing.bank_account_id, &from)
        .await
        .unwrap();
    assert_eq!(app.account_balance(&from, "2026-03-27").await.unwrap(), 0);

    let mut draft = OwnTransferDraft {
        command_id: "outgoing".into(),
        incoming_entry_id: None,
        principal_minor: 30_000,
        fee: Some(BankAllocationPart {
            account_id: expense.clone(),
            amount_minor: 1_000,
        }),
    };
    let first = app
        .confirm_own_transfer(&book, &outgoing.id, &draft)
        .await
        .unwrap();
    assert!(first.incoming_transaction_id.is_none());
    assert_eq!(
        app.account_balance(&first.transit_account_id, "2026-03-28")
            .await
            .unwrap(),
        30_000
    );
    assert_eq!(
        app.account_balance(&from, "2026-03-28").await.unwrap(),
        -31_000
    );
    let additional = allocation_draft("double-use", 0, &[(&expense, 1)]);
    assert!(
        app.confirm_bank_allocation(&book, &outgoing.id, &additional)
            .await
            .is_err()
    );

    let incoming =
        add_transfer_credit(&app, dir.path(), &book, &to, &outgoing.bank_account_id).await;
    let period = app
        .close_accounting_period(&book, "2026-03-30", "2026-03-30")
        .await
        .unwrap();
    draft.command_id = "incoming".into();
    draft.incoming_entry_id = Some(incoming);
    assert!(
        matches!(app.confirm_own_transfer(&book, &outgoing.id, &draft).await,
        Err(belladonna::Error::ClosedPeriods(ids)) if ids == vec![period.clone()])
    );
    assert_eq!(app.account_balance(&to, "2026-03-30").await.unwrap(), 0);
    app.reopen_accounting_period(&book, &period).await.unwrap();

    let completed = app
        .confirm_own_transfer(&book, &outgoing.id, &draft)
        .await
        .unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .confirm_own_transfer(&book, &outgoing.id, &draft)
            .await
            .unwrap(),
        completed
    );
    assert_eq!(
        completed.outgoing_transaction_id,
        first.outgoing_transaction_id
    );
    assert!(completed.incoming_transaction_id.is_some());
    assert_transfer_balances(&reopened, &book, &to, &first.transit_account_id).await;
}

async fn assert_transfer_balances(app: &Application, book: &str, to: &str, transit: &str) {
    assert_eq!(
        app.account_balance(transit, "2026-03-29").await.unwrap(),
        30_000
    );
    assert_eq!(app.account_balance(transit, "2026-03-30").await.unwrap(), 0);
    assert_eq!(app.account_balance(to, "2026-03-30").await.unwrap(), 30_000);
    assert_eq!(
        app.get_book_expense_report(book, "2026-03-01", "2026-03-31")
            .await
            .unwrap()
            .total_minor,
        1_000
    );
}

async fn add_transfer_credit(
    app: &Application,
    dir: &std::path::Path,
    book: &str,
    account: &str,
    previous_bank: &str,
) -> String {
    let path = write_statement(dir, "20260330", "300.00");
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("<ACCTID>42", "<ACCTID>43");
    std::fs::write(&path, text).unwrap();
    app.sync_run().await.unwrap();
    let incoming = app
        .list_bank_entries()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.bank_account_id != previous_bank)
        .unwrap();
    app.map_bank_account(book, &incoming.bank_account_id, account)
        .await
        .unwrap();
    incoming.id
}

#[tokio::test]
async fn csv_enriches_only_an_unambiguous_ofx_entry_and_keeps_both_sources() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = statement_file(dir.path());
    let csv = dir.path().join("Дополнение.csv");
    let header = "Дата платежа;Статус;Сумма платежа;Валюта платежа;MCC;Категория\n";
    let row = "28.03.2026;OK;-250,00;RUB;5411;\"Супермаркет; продукты\"\n";
    std::fs::write(&csv, format!("{header}{row}")).unwrap();
    let connection = app
        .add_ofx_connection_with_csv("Выписка", &path, Some(&csv))
        .await
        .unwrap();
    app.set_selected_connections(&[connection]).await.unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let entry = app.list_bank_entries().await.unwrap().pop().unwrap();
    assert_eq!(entry.signed_amount_minor, -25_000);
    assert_eq!(entry.mcc.as_deref(), Some("5411"));
    assert_eq!(
        entry.bank_category.as_deref(),
        Some("Супермаркет; продукты")
    );
    let sources = app.get_bank_entry_sources(&entry.id).await.unwrap();
    assert_eq!(
        sources
            .iter()
            .map(|view| view.kind.as_str())
            .collect::<Vec<_>>(),
        ["bank_entry", "bank_entry_csv"]
    );

    std::fs::write(&csv, format!("{header}{row}{row}")).unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    let run = reopened.sync_run().await.unwrap();
    assert_eq!(run.state, "partial");
    assert_eq!(
        run.connections[0].error.as_ref().unwrap()["details"]["ambiguous_rows"],
        2
    );
    assert_eq!(reopened.list_bank_entries().await.unwrap(), [entry]);
    std::fs::write(csv, "некорректный заголовок").unwrap();
    assert_eq!(reopened.sync_run().await.unwrap().state, "partial");
}

#[tokio::test]
async fn income_recognition_clears_a_bank_credit_at_the_date_received() {
    let (dir, app, book, bank, _, _) = posted_payment().await;
    let salary = ledger_account(&app, &book, "Зарплата", AccountType::Income).await;
    let entry = import_additional_entry(&app, dir.path(), "20260415", "500.00", "salary").await;
    app.post_saved_bank_entries(&book, std::slice::from_ref(&entry))
        .await
        .unwrap();
    let draft = allocation_draft("recognize-income", 0, &[(&salary, 50_000)]);
    let result = app
        .confirm_bank_allocation(&book, &entry, &draft)
        .await
        .unwrap();
    assert_eq!(result.accounting_date, "2026-04-15");
    assert_eq!(result.unallocated_minor, 0);
    assert_eq!(
        app.account_balance(&salary, "2026-04-15").await.unwrap(),
        50_000
    );
    assert_eq!(
        app.account_balance(&bank, "2026-04-15").await.unwrap(),
        125_000
    );
    assert_eq!(
        app.get_book_expense_report(&book, "2026-04-01", "2026-04-30")
            .await
            .unwrap()
            .total_minor,
        0
    );
}

#[tokio::test]
async fn tbank_csv_uses_account_amount_and_operation_time() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let ofx = dir.path().join("Выписка.ofx");
    let row = |time: &str, fitid: &str| {
        format!(
            concat!(
                "<STMTTRN><DTPOSTED>20260328{}.000[+3:MSK]</DTPOSTED>",
                "<TRNAMT>-250.5000</TRNAMT><FITID>{}</FITID><NAME>Магазин</NAME></STMTTRN>",
            ),
            time, fitid
        )
    };
    let transactions = row("124500", "first")
        + &row("124501", "second")
        + &row("124502", "third")
        + &row("124502", "fourth");
    std::fs::write(
        &ofx,
        format!(
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>RUB</CURDEF>",
                "<BANKACCTFROM><BANKID>fixture</BANKID><ACCTID>42</ACCTID></BANKACCTFROM>",
                "<BANKTRANLIST>{}</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>",
            ),
            transactions
        ),
    )
    .unwrap();
    let csv = dir.path().join("Дополнение.csv");
    std::fs::write(&csv, concat!(
        "Имя счёта;Дата операции;Сумма операции;Валюта операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория по-умолчанию;Ваша категория;MCC\n",
        "Счёт;28.03.2026 12:45:00;-200,00;EUR;-250,50;RUB;Ок;Покупки;Моя категория;5411\n",
        "Счёт;28.03.2026 12:45:01;-200,00;EUR;-250,50;RUB;Ок;Покупки;;5999\n",
        "Счёт;28.03.2026 12:45:02;-200,00;EUR;-250,50;RUB;Ок;Покупки;;5411\n",
        "Счёт;28.03.2026 12:45:02;-200,00;EUR;-250,50;RUB;Ок;Покупки;;5411\n",
        "Счёт;28.03.2026 12:45:00;-200,00;EUR;-250,50;RUB;Ошибка;Покупки;;5411\n",
    )).unwrap();
    let id = app
        .add_ofx_connection_with_csv("Т-Банк", &ofx, Some(&csv))
        .await
        .unwrap();
    app.set_selected_connections(&[id]).await.unwrap();
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "partial");
    assert_eq!(
        run.connections[0].error.as_ref().unwrap()["details"]["ambiguous_rows"],
        2
    );
    let entries: std::collections::BTreeMap<_, _> = app
        .list_bank_entries()
        .await
        .unwrap()
        .into_iter()
        .map(|view| (view.external_key.clone(), view))
        .collect();
    assert_eq!(entries.len(), 4);
    assert_eq!(entries["first"].signed_amount_minor, -25_050);
    assert_eq!(
        entries["first"].bank_category.as_deref(),
        Some("Моя категория")
    );
    assert_eq!(entries["second"].mcc.as_deref(), Some("5999"));
    assert_eq!(entries["third"].mcc, None);
    assert_eq!(entries["fourth"].mcc, None);
}

const TBANK_OFX: &str = include_str!("../crates/tbank/tests/fixtures/operations.ofx");

#[tokio::test]
async fn tbank_xml_import_keeps_account_identity_and_excludes_points_from_payments() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = dir.path().join("operations.ofx");
    std::fs::write(&path, TBANK_OFX).unwrap();
    let id = app.add_ofx_connection("Т-Банк", &path).await.unwrap();
    app.set_selected_connections(&[id]).await.unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let entries = app.list_bank_entries().await.unwrap();
    assert_eq!(entries.len(), 2);
    let purchase = &entries[0];
    assert_eq!(purchase.external_key, entries[1].external_key);
    assert_ne!(purchase.bank_account_id, entries[1].bank_account_id);
    assert_eq!(purchase.accounting_date, "2026-03-02");
    assert_eq!(purchase.counterparty_name.as_deref(), Some("Кафе & чай"));
    assert_eq!(purchase.bank_category.as_deref(), Some("Рестораны"));
    assert_eq!(entries[1].bank_category.as_deref(), Some("Бонусы"));
    assert_eq!(entries[1].signed_amount_minor, 1000);
    std::fs::write(&path, TBANK_OFX.replace("20260228", "20260227")).unwrap();
    for _ in 0..2 {
        assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
        assert_eq!(app.list_bank_entries().await.unwrap(), entries);
    }
}

#[tokio::test]
async fn tbank_user_category_from_csv_takes_priority_over_ofx_memo() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = dir.path().join("operations.ofx");
    std::fs::write(&path, TBANK_OFX).unwrap();
    let csv = dir.path().join("operations.csv");
    std::fs::write(&csv, concat!(
        "Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория по-умолчанию;Ваша категория;MCC\n",
        "02.03.2026 00:11:12;-250,50;RUB;Ок;Рестораны;Обеды;5812\n",
    )).unwrap();
    let id = app
        .add_ofx_connection_with_csv("Т-Банк", &path, Some(&csv))
        .await
        .unwrap();
    app.set_selected_connections(&[id]).await.unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let entries = app.list_bank_entries().await.unwrap();
    assert_eq!(entries[0].bank_category.as_deref(), Some("Обеды"));
    assert_eq!(entries[0].mcc.as_deref(), Some("5812"));
    assert_eq!(
        app.get_bank_entry_sources(&entries[0].id)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn invalid_ofx_amount_reports_line_and_leaves_no_partial_payments() {
    let dir = tempfile::tempdir().unwrap();
    let app = Application::open(dir.path(), true).await.unwrap();
    let path = dir.path().join("invalid.ofx");
    std::fs::write(&path, TBANK_OFX.replace("-250.5000", "-250.001")).unwrap();
    let id = app.add_ofx_connection("Т-Банк", &path).await.unwrap();
    app.set_selected_connections(&[id]).await.unwrap();
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "failed");
    let details = &run.connections[0].error.as_ref().unwrap()["details"];
    assert_eq!(details["unparsed_rows"], 1);
    assert_eq!(details["line"], 14);
    assert_eq!(app.list_bank_entries().await.unwrap().len(), 0);
}
