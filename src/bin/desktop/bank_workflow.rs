use super::required;
use belladonna::Result;
use belladonna::application::{Application, BankCardDraft, BankPaymentReviewDraft};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    let book = required(input, "book")?;
    let entry = required(input, "entry")?;
    match action {
        "ledger_bank_review" => {
            let bank = required(input, "bank_account")?;
            let (matches, origins, cards, allocations, transfer) = tokio::try_join!(
                app.list_bank_manual_matches(book, entry),
                app.get_bank_entry_sources(entry),
                app.list_bank_cards(bank),
                app.get_bank_allocation_history(book, entry),
                app.get_own_transfer(book, entry),
            )?;
            Ok(json!({"matches":matches, "origins":origins, "cards":cards,
                      "allocations":allocations, "transfer":transfer}))
        }
        "ledger_bank_resolve" => {
            let transaction = required(input, "transaction")?;
            if let Some(review) = input.get("review").filter(|value| !value.is_null()) {
                let mut review = review.clone();
                review["command_id"] = json!(uuid::Uuid::new_v4().to_string());
                let draft: BankPaymentReviewDraft = serde_json::from_value(review)?;
                let transaction_id = app
                    .confirm_bank_payment_review(book, entry, transaction, &draft)
                    .await?;
                return Ok(json!({"transaction_id":transaction_id}));
            }
            let decision = serde_json::from_value(input["decision"].clone())?;
            let corrected = app
                .confirm_bank_manual_match(book, entry, transaction, decision)
                .await?;
            Ok(json!({"transaction_id":corrected}))
        }
        "ledger_bank_card_assign" => {
            app.assign_bank_entry_card(entry, required(input, "card")?)
                .await?;
            Ok(Value::Null)
        }
        "ledger_bank_card_close" => {
            app.close_bank_card(required(input, "card")?).await?;
            Ok(Value::Null)
        }
        "ledger_bank_card_create" | "ledger_bank_card_edit" | "ledger_bank_card_replace" => {
            let draft = BankCardDraft {
                display_name: optional(input, "display_name"),
                last_four: optional(input, "last_four"),
                expires_in_month: optional(input, "expires_in_month"),
            };
            let card = match action {
                "ledger_bank_card_create" => {
                    app.create_bank_card(required(input, "bank_account")?, draft)
                        .await?
                }
                "ledger_bank_card_edit" => {
                    app.update_bank_card(required(input, "card")?, draft)
                        .await?
                }
                _ => {
                    app.replace_bank_card(required(input, "card")?, draft)
                        .await?
                }
            };
            Ok(serde_json::to_value(card)?)
        }
        _ => super::bank_accounting::perform(app, action, input).await,
    }
}

fn optional(input: &Value, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}
