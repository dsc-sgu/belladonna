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
