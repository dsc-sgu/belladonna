use super::required;
use belladonna::application::{Application, PurchaseDraft, PurchaseEvidenceDraft, SettlementDraft};
use belladonna::{Error, Result};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    match action {
        "economy_state" => {
            let (purchases, payments, obligations) = tokio::try_join!(
                app.get_purchase_history(),
                app.get_payments(),
                app.get_obligations()
            )?;
            Ok(json!({ "purchases": purchases, "payments": payments, "obligations": obligations }))
        }
        "economy_record_purchase" => {
            let draft = PurchaseDraft {
                title: required(input, "title")?.to_owned(),
                acquired_on: required(input, "acquired_on")?.to_owned(),
                amount_minor: minor_amount(input)?,
                currency_code: Some("RUB".to_owned()),
            };
            Ok(serde_json::to_value(app.record_purchase(draft).await?)?)
        }
        "economy_link_evidence" => {
            let draft = PurchaseEvidenceDraft {
                expected_revision: integer(input, "expected_revision")?,
                evidence: serde_json::from_value(input["evidence"].clone())?,
            };
            Ok(serde_json::to_value(
                app.confirm_evidence_links(required(input, "purchase")?, draft)
                    .await?,
            )?)
        }
        "economy_preview" => {
            let draft = json!({
                "command_id": uuid::Uuid::new_v4().to_string(),
                "payment_revision": integer(input, "payment_revision")?,
                "parts": [{
                    "obligation_id": required(input, "obligation")?,
                    "obligation_revision": integer(input, "obligation_revision")?,
                    "amount_minor": minor_amount(input)?,
                }]
            });
            let preview = app
                .preview_settlement(
                    required(input, "payment")?,
                    serde_json::from_value(draft.clone())?,
                )
                .await?;
            let mut view = serde_json::to_value(preview)?;
            view["draft"] = draft;
            Ok(view)
        }
        "economy_confirm" => {
            let draft: SettlementDraft = serde_json::from_value(input["draft"].clone())?;
            Ok(serde_json::to_value(
                app.confirm_settlement(required(input, "payment")?, draft)
                    .await?,
            )?)
        }
        _ => Err(Error::Invalid("Неизвестная операция покупки или погашения")),
    }
}

fn minor_amount(input: &Value) -> Result<i64> {
    required(input, "amount_minor")?
        .trim()
        .parse()
        .map_err(|_| Error::Invalid("Укажите сумму целым числом копеек"))
}

fn integer(input: &Value, key: &str) -> Result<i64> {
    input[key]
        .as_i64()
        .ok_or(Error::Invalid("Обновите данные для подтверждения"))
}
