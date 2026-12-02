use super::{required, required_revision};
use belladonna::application::{
    Application, PurchaseDraft, PurchaseEvidenceDraft, RepaymentPart, SettlementDraft,
    SettlementRecognitionDraft, SettlementRecognitionPart,
};
use belladonna::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize, Serialize)]
struct PreparedSettlement {
    draft: SettlementDraft,
    recognition: Option<SettlementRecognitionDraft>,
}

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    match action {
        "economy_state" => {
            let history = async {
                if input["archived"].as_bool() == Some(true) {
                    app.get_archived_purchases().await
                } else {
                    app.get_purchase_history().await
                }
            };
            let (purchases, payments, obligations, books) = tokio::try_join!(
                history,
                app.get_payments(),
                app.get_obligations(),
                app.get_books()
            )?;
            Ok(
                json!({ "purchases": purchases, "payments": payments, "obligations": obligations, "books": books }),
            )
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
                expected_revision: required_revision(input, "expected_revision")?,
                evidence: serde_json::from_value(input["evidence"].clone())?,
            };
            Ok(serde_json::to_value(
                app.confirm_evidence_links(required(input, "purchase")?, draft)
                    .await?,
            )?)
        }
        "economy_accounts" => Ok(serde_json::to_value(
            app.get_ledger_accounts(required(input, "book")?, false)
                .await?,
        )?),
        "economy_reopen" => {
            app.reopen_accounting_period(required(input, "book")?, required(input, "period")?)
                .await?;
            Ok(Value::Null)
        }
        "economy_preview" => prepare_settlement(app, input).await,
        "economy_confirm" => {
            let prepared: PreparedSettlement = serde_json::from_str(required(input, "draft")?)?;
            let id = required(input, "payment")?;
            if let Some(recognition) = prepared.recognition {
                Ok(serde_json::to_value(
                    app.confirm_settlement_with_recognition(id, &prepared.draft, &recognition)
                        .await?,
                )?)
            } else {
                Ok(serde_json::to_value(
                    app.confirm_settlement(id, prepared.draft).await?,
                )?)
            }
        }
        _ => Err(Error::Invalid("Неизвестная операция покупки или погашения")),
    }
}

async fn prepare_settlement(app: &Application, input: &Value) -> Result<Value> {
    let amount = minor_amount(input)?;
    let draft = SettlementDraft {
        command_id: uuid::Uuid::new_v4().to_string(),
        payment_revision: required_revision(input, "payment_revision")?,
        parts: vec![RepaymentPart {
            obligation_id: required(input, "obligation")?.to_owned(),
            obligation_revision: required_revision(input, "obligation_revision")?,
            amount_minor: amount,
            currency_code: None,
        }],
    };
    let recognition = input["book"]
        .as_str()
        .filter(|book| !book.is_empty())
        .map(|book| {
            Ok::<_, Error>(SettlementRecognitionDraft {
                book_id: book.to_owned(),
                classifications: vec![SettlementRecognitionPart {
                    part_index: 0,
                    account_id: required(input, "account")?.to_owned(),
                    amount_minor: amount,
                }],
            })
        })
        .transpose()?;
    let id = required(input, "payment")?;
    let mut view = if let Some(recognition) = &recognition {
        serde_json::to_value(
            app.preview_settlement_with_recognition(id, &draft, recognition)
                .await?,
        )?
    } else {
        let view = app
            .preview_settlement(id, serde_json::from_value(serde_json::to_value(&draft)?)?)
            .await?;
        serde_json::to_value(view)?
    };
    view["draft"] = serde_json::to_value(serde_json::to_string(&PreparedSettlement {
        draft,
        recognition,
    })?)?;
    Ok(view)
}

fn minor_amount(input: &Value) -> Result<i64> {
    required(input, "amount_minor")?
        .trim()
        .parse()
        .map_err(|_| Error::Invalid("Укажите сумму целым числом копеек"))
}
