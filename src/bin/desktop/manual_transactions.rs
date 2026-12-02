use super::required;
use belladonna::application::{
    Application, ManualTransactionChange, ManualTransactionChangeDraft, ManualTransactionDraft,
    PostingDraft,
};
use belladonna::{Error, Result};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    let book = required(input, "book")?;
    if action == "ledger_manual_create" {
        let draft = ManualTransactionDraft {
            book_id: book.to_owned(),
            accounting_date: required(input, "accounting_date")?.to_owned(),
            description: required(input, "description")?.to_owned(),
            postings: postings(input)?,
        };
        return Ok(json!({"transaction_id":app.create_manual_transaction(draft).await?}));
    }
    let id = required(input, "transaction")?;
    match action {
        "ledger_manual_history" => Ok(serde_json::to_value(
            app.get_manual_transaction_history(book, id).await?,
        )?),
        "ledger_manual_preview" => {
            let accounting_date = required(input, "accounting_date")?.to_owned();
            let change = match required(input, "kind")? {
                "cancel" => ManualTransactionChange::Cancel { accounting_date },
                "amend" => ManualTransactionChange::Amend {
                    accounting_date,
                    description: required(input, "description")?.to_owned(),
                    postings: postings(input)?,
                },
                _ => return Err(Error::Invalid("Выберите вид исправления")),
            };
            let draft = ManualTransactionChangeDraft {
                command_id: uuid::Uuid::new_v4().to_string(),
                expected_revision: input["expected_revision"]
                    .as_i64()
                    .ok_or(Error::Invalid("Перечитайте версию транзакции"))?,
                reason: required(input, "reason")?.to_owned(),
                change,
            };
            let preview = app
                .preview_manual_transaction_change(book, id, &draft)
                .await?;
            Ok(json!({"preview":preview, "draft":serde_json::to_string(&draft)?}))
        }
        "ledger_manual_confirm" => {
            let draft = serde_json::from_str(required(input, "draft")?)?;
            Ok(serde_json::to_value(
                app.change_manual_transaction(book, id, &draft).await?,
            )?)
        }
        "ledger_manual_reopen" => {
            app.reopen_accounting_period(book, required(input, "period")?)
                .await?;
            Ok(Value::Null)
        }
        _ => Err(Error::Invalid("Неизвестная операция ручной транзакции")),
    }
}

fn postings(input: &Value) -> Result<Vec<PostingDraft>> {
    input["postings"]
        .as_array()
        .ok_or(Error::Invalid("Укажите проводки"))?
        .iter()
        .map(|row| {
            let amount_minor = required(row, "amount_minor")?
                .trim()
                .parse()
                .map_err(|_| Error::Invalid("Укажите сумму целым числом копеек"))?;
            Ok(PostingDraft {
                account_id: required(row, "account_id")?.to_owned(),
                amount_minor,
                side: serde_json::from_value(row["side"].clone())?,
            })
        })
        .collect()
}
