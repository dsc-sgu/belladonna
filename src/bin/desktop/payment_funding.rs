use super::{required, required_revision};
use belladonna::application::{Application, ManualPaymentPostingDraft, PaymentDraft};
use belladonna::{Error, Result};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    match action {
        "economy_payment_record" => {
            let draft = PaymentDraft {
                paid_on: required(input, "paid_on")?.to_owned(),
                direction: serde_json::from_value(input["direction"].clone())?,
                currency_code: "RUB".to_owned(),
                amount_minor: required(input, "amount_minor")?
                    .trim()
                    .parse()
                    .map_err(|_| Error::Invalid("Укажите сумму целым числом копеек"))?,
            };
            Ok(serde_json::to_value(app.register_payment(draft).await?)?)
        }
        "economy_payment_state" => {
            let id = required(input, "payment")?;
            let (payment, funding, books, bank_entries, counterparties) = tokio::try_join!(
                app.get_payment(id),
                app.get_payment_funding(id),
                app.get_books(),
                app.list_bank_entries(),
                app.get_counterparties(),
            )?;
            Ok(json!({"payment":payment, "funding":funding, "books":books,
                     "bank_entries":bank_entries, "counterparties":counterparties}))
        }
        "economy_payment_accounts" => Ok(serde_json::to_value(
            app.get_ledger_accounts(required(input, "book")?, false)
                .await?,
        )?),
        "economy_payment_set_funding" => {
            let id = required(input, "payment")?;
            let revision = required_revision(input, "revision")?;
            let funding = serde_json::from_value(input["funding"].clone())?;
            let revision = app.set_payment_funding(id, revision, &funding).await?;
            Ok(json!({"id":id, "revision":revision}))
        }
        "economy_payment_post" => {
            let draft = ManualPaymentPostingDraft {
                command_id: uuid::Uuid::new_v4().to_string(),
                expected_revision: required_revision(input, "revision")?,
                money_account_id: required(input, "account")?.to_owned(),
                parts: Vec::new(),
            };
            let transaction = app
                .post_manual_payment(
                    required(input, "book")?,
                    required(input, "payment")?,
                    &draft,
                )
                .await?;
            Ok(json!({"transaction_id":transaction}))
        }
        _ => Err(Error::Invalid("Неизвестная операция ручного платежа")),
    }
}
