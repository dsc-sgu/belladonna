use belladonna::application::{
    Application, ObligationDirection, ObligationDraft, PaymentDirection, PaymentDraft,
    PurchaseDraft, RepaymentPart, SettlementDraft,
};
use std::path::Path;

async fn purchase_with_debt(path: &Path) -> (Application, String) {
    let app = Application::open(path, true).await.unwrap();
    let purchase = app
        .record_purchase(PurchaseDraft {
            title: "Продукты".into(),
            acquired_on: "2026-03-28".into(),
            currency_code: Some("RUB".into()),
            amount_minor: 100_000,
        })
        .await
        .unwrap();
    let party = app.register_counterparty("Магазин").await.unwrap();
    let obligation = app
        .register_obligation(ObligationDraft {
            purchase_id: Some(purchase.id),
            counterparty_id: party,
            direction: ObligationDirection::Payable,
            currency_code: "RUB".into(),
            amount_minor: 100_000,
        })
        .await
        .unwrap();
    (app, obligation.id)
}

async fn pay(app: &Application, amount_minor: i64) -> String {
    app.register_payment(PaymentDraft {
        paid_on: "2026-04-04".into(),
        direction: PaymentDirection::Outgoing,
        currency_code: "RUB".into(),
        amount_minor,
    })
    .await
    .unwrap()
    .id
}

fn draft(command_id: &str, obligation: &str, revision: i64, amount_minor: i64) -> SettlementDraft {
    SettlementDraft {
        command_id: command_id.to_owned(),
        payment_revision: 1,
        parts: vec![RepaymentPart {
            obligation_id: obligation.to_owned(),
            obligation_revision: revision,
            amount_minor,
            currency_code: None,
        }],
    }
}

#[tokio::test]
async fn a_second_payment_can_only_consume_the_remaining_obligation() {
    let directory = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(directory.path()).await;
    let first = pay(&app, 80_000).await;
    let second = pay(&app, 70_000).await;
    app.confirm_settlement(&first, draft("first", &obligation, 1, 80_000))
        .await
        .unwrap();

    let error = app
        .confirm_settlement(&second, draft("too-much", &obligation, 2, 20_001))
        .await
        .unwrap_err()
        .response();
    assert_eq!(error["code"], "allocation_exceeds_obligation");
    assert_eq!(error["details"]["available_minor"], 20_000);
    let result = app
        .confirm_settlement(&second, draft("second", &obligation, 2, 20_000))
        .await
        .unwrap();
    assert_eq!(result.remaining_payment_minor, 50_000);
    assert_eq!(result.obligations[0].remaining_minor, 0);
    drop(app);
    let app = Application::open(directory.path(), false).await.unwrap();
    assert_eq!(
        app.get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        0
    );
    let repeated = app
        .confirm_settlement(&second, draft("second", &obligation, 2, 20_000))
        .await
        .unwrap();
    assert_eq!(repeated, result);
}

#[tokio::test]
async fn two_clients_cannot_spend_the_same_open_balance() {
    let directory = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(directory.path()).await;
    let initial = pay(&app, 80_000).await;
    app.confirm_settlement(&initial, draft("initial", &obligation, 1, 80_000))
        .await
        .unwrap();

    let first = pay(&app, 70_000).await;
    let second = pay(&app, 70_000).await;
    let other = Application::open(directory.path(), false).await.unwrap();
    let (left, right) = tokio::join!(
        app.confirm_settlement(&first, draft("left", &obligation, 2, 20_000)),
        other.confirm_settlement(&second, draft("right", &obligation, 2, 20_000)),
    );
    let (success, rejected) = match (left, right) {
        (Ok(success), Err(rejected)) | (Err(rejected), Ok(success)) => (success, rejected),
        pair => panic!("Ожидалось ровно одно погашение: {pair:?}"),
    };
    assert_eq!(success.remaining_payment_minor, 50_000);
    assert_eq!(rejected.response()["code"], "revision_conflict");
    let reopened = Application::open(directory.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        0
    );
}

#[tokio::test]
async fn failure_of_the_last_part_keeps_the_first_obligation_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(directory.path()).await;
    let another = app
        .register_obligation(ObligationDraft {
            purchase_id: None,
            counterparty_id: app.register_counterparty("Поставщик").await.unwrap(),
            direction: ObligationDirection::Payable,
            currency_code: "RUB".into(),
            amount_minor: 50_000,
        })
        .await
        .unwrap();
    let payment = pay(&app, 30_000).await;
    let mut command = draft("split", &obligation, 1, 20_000);
    command.parts.push(RepaymentPart {
        obligation_id: another.id,
        obligation_revision: 1,
        amount_minor: 11_000,
        currency_code: None,
    });
    let error = app.confirm_settlement(&payment, command).await.unwrap_err();
    assert_eq!(error.response()["code"], "allocation_exceeds_payment");
    let reopened = Application::open(directory.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        100_000
    );
    let result = reopened
        .confirm_settlement(&payment, draft("whole", &obligation, 1, 30_000))
        .await
        .unwrap();
    assert_eq!(result.remaining_payment_minor, 0);
}

#[tokio::test]
async fn preview_keeps_balances_and_versions_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(directory.path()).await;
    let payment = pay(&app, 70_000).await;
    let result = app
        .preview_settlement(&payment, draft("preview", &obligation, 1, 25_000))
        .await
        .unwrap();
    assert_eq!(result.available_payment_minor, 70_000);
    assert_eq!(result.remaining_payment_minor, 45_000);
    assert_eq!(result.obligations[0].remaining_minor, 75_000);
    assert_eq!(
        app.get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        100_000
    );
    let confirmed = app
        .confirm_settlement(&payment, draft("preview", &obligation, 1, 25_000))
        .await
        .unwrap();
    assert_eq!(confirmed.remaining_payment_minor, 45_000);
}

#[tokio::test]
async fn advances_are_reserved_once_and_used_without_a_second_payment() {
    use belladonna::application::{
        AdvanceApplicationDraft, AdvanceRefundDraft, AdvanceReserveDraft,
    };

    let dir = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(dir.path()).await;
    let debt = app.get_obligation(&obligation).await.unwrap();
    let payment = pay(&app, 100_000).await;
    let reserve = AdvanceReserveDraft {
        command_id: "reserve-prepayment".into(),
        payment_revision: 1,
        counterparty_id: debt.counterparty_id,
        amount_minor: 100_000,
        recognition: None,
    };
    let advance = app.reserve_advance(&payment, &reserve).await.unwrap();
    assert_eq!(advance.remaining_minor, 100_000);
    assert_eq!(app.get_payment(&payment).await.unwrap().remaining_minor, 0);
    let allocation = AdvanceApplicationDraft {
        command_id: "apply-prepayment".into(),
        advance_revision: advance.revision,
        obligation_id: obligation.clone(),
        obligation_revision: debt.revision,
        amount_minor: 40_000,
        applied_on: "2026-04-06".into(),
        recognition_account_id: None,
    };
    let applied = app.apply_advance(&advance.id, &allocation).await.unwrap();
    assert_eq!(applied.advance.remaining_minor, 60_000);
    assert_eq!(applied.obligation.as_ref().unwrap().remaining_minor, 60_000);
    assert_eq!(app.get_payments().await.unwrap().len(), 1);
    let other = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        other.apply_advance(&advance.id, &allocation).await.unwrap(),
        applied
    );
    assert_eq!(
        other
            .get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        60_000
    );
    let incoming = app
        .register_payment(PaymentDraft {
            paid_on: "2026-04-10".into(),
            direction: PaymentDirection::Incoming,
            currency_code: "RUB".into(),
            amount_minor: 10_000,
        })
        .await
        .unwrap();
    let refund = AdvanceRefundDraft {
        command_id: "return-prepayment".into(),
        advance_revision: applied.advance.revision,
        refund_payment_id: incoming.id.clone(),
        refund_payment_revision: incoming.revision,
        amount_minor: 10_000,
    };
    let returned = other.refund_advance(&advance.id, &refund).await.unwrap();
    assert_eq!(returned.advance.remaining_minor, 50_000);
    assert_eq!(
        other
            .get_payment(&incoming.id)
            .await
            .unwrap()
            .remaining_minor,
        0
    );
    assert_eq!(
        other.get_payment(&payment).await.unwrap().remaining_minor,
        0
    );
}

#[tokio::test]
async fn applying_a_booked_advance_reclassifies_it_on_the_application_date() {
    use belladonna::application::AdvanceApplicationDraft;

    let dir = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(dir.path()).await;
    let (book, accounts) = settlement_book(&app).await;
    let debt = app.get_obligation(&obligation).await.unwrap();
    let advance = book_advance(&app, &book.id, &accounts[0], debt.counterparty_id).await;
    let advance_account = advance.advance_account_id.as_deref().unwrap();
    assert!(advance.reserve_transaction_id.is_some());
    assert_eq!(
        app.account_balance(advance_account, "2026-04-30")
            .await
            .unwrap(),
        100_000
    );
    let draft = AdvanceApplicationDraft {
        command_id: "reclassify-advance".into(),
        advance_revision: advance.revision,
        obligation_id: obligation.clone(),
        obligation_revision: debt.revision,
        amount_minor: 40_000,
        applied_on: "2026-05-04".into(),
        recognition_account_id: Some(accounts[1].clone()),
    };
    let period = app
        .close_accounting_period(&book.id, "2026-05-01", "2026-05-31")
        .await
        .unwrap();
    assert!(matches!(app.apply_advance(&advance.id, &draft).await,
        Err(belladonna::Error::ClosedPeriods(ids)) if ids == [period.clone()]));
    assert_eq!(app.get_advance(&advance.id).await.unwrap(), advance);
    assert_eq!(
        app.get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        100_000
    );
    app.reopen_accounting_period(&book.id, &period)
        .await
        .unwrap();
    let applied = app.apply_advance(&advance.id, &draft).await.unwrap();
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        reopened.apply_advance(&advance.id, &draft).await.unwrap(),
        applied
    );
    assert_eq!(applied.advance.remaining_minor, 60_000);
    assert_eq!(applied.obligation.as_ref().unwrap().remaining_minor, 60_000);
    assert_eq!(
        reopened
            .account_balance(advance_account, "2026-05-04")
            .await
            .unwrap(),
        60_000
    );
    assert_eq!(
        reopened
            .account_balance(&accounts[0], "2026-05-04")
            .await
            .unwrap(),
        -100_000
    );
    let journal = reopened.book_journal(&book.id).await.unwrap();
    let reclassification = journal
        .iter()
        .find(|row| Some(&row.id) == applied.transaction_id.as_ref())
        .unwrap();
    assert_eq!(reclassification.accounting_date, "2026-05-04");
    assert_eq!(
        journal
            .iter()
            .filter(|row| row
                .postings
                .iter()
                .any(|posting| posting.account_id == accounts[0]))
            .count(),
        1
    );
    assert_eq!(
        reopened
            .get_book_expense_report(&book.id, "2026-04-01", "2026-04-30")
            .await
            .unwrap()
            .total_minor,
        0
    );
    assert_eq!(
        reopened
            .get_book_expense_report(&book.id, "2026-05-01", "2026-05-31")
            .await
            .unwrap()
            .total_minor,
        40_000
    );
}

async fn book_advance(
    app: &Application,
    book: &str,
    money_account: &str,
    counterparty: String,
) -> belladonna::application::AdvanceView {
    use belladonna::application::{
        AccountDraft, AccountType, AdvanceReserveDraft, AdvanceReserveRecognition,
        ManualPaymentPostingDraft, PaymentFunding,
    };

    let advance_account = app
        .configure_account(AccountDraft {
            book_id: book.to_owned(),
            name: "Авансы поставщикам".into(),
            account_type: AccountType::Asset,
            starts_on: "2026-03-01".into(),
            opening_minor: None,
        })
        .await
        .unwrap();
    let payment = pay(app, 100_000).await;
    let revision = app
        .set_payment_funding(&payment, 1, &PaymentFunding::Cash)
        .await
        .unwrap();
    app.post_manual_payment(
        book,
        &payment,
        &ManualPaymentPostingDraft {
            command_id: "advance-payment".into(),
            expected_revision: revision,
            money_account_id: money_account.to_owned(),
            parts: vec![],
        },
    )
    .await
    .unwrap();
    app.reserve_advance(
        &payment,
        &AdvanceReserveDraft {
            command_id: "recognize-advance".into(),
            payment_revision: revision + 1,
            counterparty_id: counterparty,
            amount_minor: 100_000,
            recognition: Some(AdvanceReserveRecognition {
                book_id: book.to_owned(),
                account_id: advance_account.id.clone(),
            }),
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_settlement_can_recognize_the_paid_part_atomically_in_the_book() {
    use belladonna::application::{
        ManualPaymentPostingDraft, PaymentFunding, SettlementRecognitionDraft,
        SettlementRecognitionPart,
    };

    let dir = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(dir.path()).await;
    let payment = pay(&app, 70_000).await;
    let (book, ids) = settlement_book(&app).await;
    let revision = app
        .set_payment_funding(&payment, 1, &PaymentFunding::Cash)
        .await
        .unwrap();
    app.post_manual_payment(
        &book.id,
        &payment,
        &ManualPaymentPostingDraft {
            command_id: "funded-payment".into(),
            expected_revision: revision,
            money_account_id: ids[0].clone(),
            parts: Vec::new(),
        },
    )
    .await
    .unwrap();

    let mut settlement = draft("settle-and-recognize", &obligation, 1, 20_000);
    settlement.payment_revision = revision + 1;
    let recognition = SettlementRecognitionDraft {
        book_id: book.id.clone(),
        classifications: vec![SettlementRecognitionPart {
            part_index: 0,
            account_id: ids[1].clone(),
            amount_minor: 20_000,
        }],
    };
    let period = app
        .close_accounting_period(&book.id, "2026-04-01", "2026-04-30")
        .await
        .unwrap();
    let preview = app
        .preview_settlement_with_recognition(&payment, &settlement, &recognition)
        .await
        .unwrap();
    assert_eq!(preview.settlement.remaining_payment_minor, 50_000);
    assert_eq!(preview.closed_period_ids, std::slice::from_ref(&period));
    assert!(
        matches!(app.confirm_settlement_with_recognition(&payment, &settlement, &recognition).await,
        Err(belladonna::Error::ClosedPeriods(ids)) if ids == vec![period.clone()])
    );
    assert_eq!(
        app.get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        100_000
    );
    app.reopen_accounting_period(&book.id, &period)
        .await
        .unwrap();
    let result = app
        .confirm_settlement_with_recognition(&payment, &settlement, &recognition)
        .await
        .unwrap();
    assert_eq!(result.settlement.remaining_payment_minor, 50_000);
    assert_eq!(result.settlement.obligations[0].remaining_minor, 80_000);
    let reopened = Application::open(dir.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .confirm_settlement_with_recognition(&payment, &settlement, &recognition)
            .await
            .unwrap(),
        result
    );
    assert_eq!(
        reopened
            .account_balance(&ids[0], "2026-04-04")
            .await
            .unwrap(),
        -70_000
    );
    assert_eq!(
        reopened
            .account_balance(&ids[1], "2026-04-04")
            .await
            .unwrap(),
        20_000
    );
}

#[tokio::test]
async fn later_recognition_keeps_the_confirmed_repayment_and_posts_once() {
    use belladonna::application::{
        ConfirmedSettlementRecognitionDraft, ManualPaymentPostingDraft, PaymentFunding,
        SettlementRecognitionDraft, SettlementRecognitionPart,
    };

    let directory = tempfile::tempdir().unwrap();
    let (app, obligation) = purchase_with_debt(directory.path()).await;
    let (book, accounts) = settlement_book(&app).await;
    let payment = pay(&app, 70_000).await;
    let revision = app
        .set_payment_funding(&payment, 1, &PaymentFunding::Cash)
        .await
        .unwrap();
    app.post_manual_payment(
        &book.id,
        &payment,
        &ManualPaymentPostingDraft {
            command_id: "later-recognition-funding".into(),
            expected_revision: revision,
            money_account_id: accounts[0].clone(),
            parts: vec![],
        },
    )
    .await
    .unwrap();
    let mut repayment = draft("confirm-without-book", &obligation, 1, 20_000);
    repayment.payment_revision = revision + 1;
    let settled = app.confirm_settlement(&payment, repayment).await.unwrap();
    let parts = app.list_confirmed_settlement_parts(&payment).await.unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].id, settled.allocation_ids[0]);
    assert_eq!(parts[0].amount_minor, 20_000);
    let mut recognition = ConfirmedSettlementRecognitionDraft {
        command_id: "recognize-afterwards".into(),
        payment_revision: settled.payment_revision,
        allocation_ids: vec![parts[0].id.clone()],
        recognition: SettlementRecognitionDraft {
            book_id: book.id.clone(),
            classifications: vec![SettlementRecognitionPart {
                part_index: 0,
                account_id: accounts[1].clone(),
                amount_minor: 20_000,
            }],
        },
    };
    let preview = app
        .preview_recognition(&payment, &recognition)
        .await
        .unwrap();
    assert_eq!(preview.accounting_date, "2026-04-04");
    assert_eq!(preview.postings.len(), 2);
    let recognized = app.apply_recognition(&payment, &recognition).await.unwrap();
    let reopened = Application::open(directory.path(), false).await.unwrap();
    assert_eq!(
        reopened
            .apply_recognition(&payment, &recognition)
            .await
            .unwrap(),
        recognized
    );
    recognition.command_id = "duplicate-recognition".into();
    assert!(
        reopened
            .apply_recognition(&payment, &recognition)
            .await
            .is_err()
    );
    assert_eq!(
        reopened
            .get_obligation(&obligation)
            .await
            .unwrap()
            .remaining_minor,
        80_000
    );
    assert_eq!(
        reopened
            .get_payment(&payment)
            .await
            .unwrap()
            .remaining_minor,
        50_000
    );
    assert_eq!(
        reopened
            .account_balance(&accounts[0], "2026-04-04")
            .await
            .unwrap(),
        -70_000
    );
    assert_eq!(
        reopened
            .get_book_expense_report(&book.id, "2026-04-01", "2026-04-30")
            .await
            .unwrap()
            .total_minor,
        20_000
    );
}

async fn settlement_book(app: &Application) -> (belladonna::application::BookView, Vec<String>) {
    use belladonna::application::{AccountDraft, AccountType};
    let book = app.create_book("Дом").await.unwrap();
    let mut ids = Vec::new();
    for (name, account_type) in [
        ("Наличные", AccountType::Asset),
        ("Продукты", AccountType::Expense),
    ] {
        ids.push(
            app.configure_account(AccountDraft {
                book_id: book.id.clone(),
                name: name.into(),
                account_type,
                starts_on: "2026-03-01".into(),
                opening_minor: None,
            })
            .await
            .unwrap()
            .id,
        );
    }
    (book, ids)
}
