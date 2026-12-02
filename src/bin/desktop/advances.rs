use super::{required, required_revision};
use belladonna::application::{
    AdvanceApplicationDraft, AdvanceRefundDraft, AdvanceReserveDraft, Application,
};
use belladonna::{Error, Result};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    if action == "economy_advance_state" {
        let (advances, counterparties, payments, obligations, books) = tokio::try_join!(
            app.get_advances(),
            app.get_counterparties(),
            app.get_payments(),
            app.get_obligations(),
            app.get_books(),
        )?;
        return Ok(json!({"advances":advances, "counterparties":counterparties,
            "payments":payments, "obligations":obligations, "books":books}));
    }
    if action == "economy_advance_accounts" {
        return Ok(serde_json::to_value(
            app.get_ledger_accounts(required(input, "book")?, false)
                .await?,
        )?);
    }
    let amount = required(input, "amount_minor")?
        .trim()
        .parse()
        .map_err(|_| Error::Invalid("Укажите сумму целым числом копеек"))?;
    let command = uuid::Uuid::new_v4().to_string();
    let result = match action {
        "economy_advance_reserve" => {
            let draft = AdvanceReserveDraft {
                command_id: command,
                amount_minor: amount,
                payment_revision: required_revision(input, "payment_revision")?,
                counterparty_id: required(input, "counterparty")?.to_owned(),
                recognition: serde_json::from_value(input["recognition"].clone())?,
            };
            let advance = app
                .reserve_advance(required(input, "payment")?, &draft)
                .await?;
            json!({"advance":advance})
        }
        "economy_advance_apply" => {
            let draft = AdvanceApplicationDraft {
                command_id: command,
                amount_minor: amount,
                advance_revision: required_revision(input, "advance_revision")?,
                obligation_id: required(input, "obligation")?.to_owned(),
                obligation_revision: required_revision(input, "obligation_revision")?,
                applied_on: required(input, "applied_on")?.to_owned(),
                recognition_account_id: input["recognition_account_id"].as_str().map(str::to_owned),
            };
            serde_json::to_value(
                app.apply_advance(required(input, "advance")?, &draft)
                    .await?,
            )?
        }
        "economy_advance_refund" => {
            let draft = AdvanceRefundDraft {
                command_id: command,
                amount_minor: amount,
                advance_revision: required_revision(input, "advance_revision")?,
                refund_payment_id: required(input, "payment")?.to_owned(),
                refund_payment_revision: required_revision(input, "payment_revision")?,
            };
            serde_json::to_value(
                app.refund_advance(required(input, "advance")?, &draft)
                    .await?,
            )?
        }
        _ => return Err(Error::Invalid("Неизвестная операция аванса")),
    };
    Ok(result)
}
