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
