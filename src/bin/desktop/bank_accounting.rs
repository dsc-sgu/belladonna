use super::{required, required_revision};
use belladonna::application::{
    Application, BankAllocationDraft, BankAllocationPart, BankRefundDraft,
    ExtendAccountHistoryDraft, OwnTransferDraft,
};
use belladonna::{Error, Result};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    let book = required(input, "book")?;
    let entry = required(input, "entry")?;
    match action {
        "ledger_bank_allocate" => {
            let draft = BankAllocationDraft {
                command_id: command_id(),
                expected_revision: required_revision(input, "revision")?,
                confirmed_on: required(input, "confirmed_on")?.to_owned(),
                parts: parts(input)?,
            };
            Ok(serde_json::to_value(
                app.confirm_bank_allocation(book, entry, &draft).await?,
            )?)
        }
        "ledger_bank_refund" => {
            let draft = BankRefundDraft {
                command_id: command_id(),
                original_bank_entry_id: optional_id(input, "original"),
                refund_document_id: optional_id(input, "refund_document_id"),
                original_purchase_id: optional_id(input, "original_purchase_id"),
                parts: parts(input)?,
            };
            Ok(json!({"transaction_id":app.confirm_bank_refund(book, entry, &draft).await?}))
        }
        "ledger_bank_transfer" => {
            let fee = input["fee"]
                .as_object()
                .map(|_| part(&input["fee"]))
                .transpose()?;
            let draft = OwnTransferDraft {
                command_id: command_id(),
                incoming_entry_id: optional_id(input, "incoming"),
                principal_minor: minor(input, "principal_minor")?,
                fee,
            };
            Ok(serde_json::to_value(
                app.confirm_own_transfer(book, entry, &draft).await?,
            )?)
        }
        "ledger_bank_start_preview" | "ledger_bank_start_confirm" => {
            let account = required(input, "account")?;
            let draft = ExtendAccountHistoryDraft {
                command_id: optional_id(input, "command_id").unwrap_or_else(command_id),
                expected_starts_on: required(input, "expected_starts_on")?.to_owned(),
                starts_on: required(input, "starts_on")?.to_owned(),
                bank_entry_ids: vec![entry.to_owned()],
            };
            if action == "ledger_bank_start_preview" {
                let preview = app
                    .preview_account_history_extension(account, &draft)
                    .await?;
                Ok(json!({"preview":preview, "command_id":draft.command_id}))
            } else {
                Ok(serde_json::to_value(
                    app.extend_account_history(account, &draft).await?,
                )?)
            }
        }
        "ledger_bank_reopen" => {
            app.reopen_accounting_period(book, required(input, "period")?)
                .await?;
            Ok(Value::Null)
        }
        _ => Err(Error::Invalid("Неизвестная операция строки выписки")),
    }
}

fn command_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn optional_id(input: &Value, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn minor(input: &Value, key: &str) -> Result<i64> {
    required(input, key)?
        .trim()
        .parse()
        .map_err(|_| Error::Invalid("Укажите сумму целым числом копеек"))
}

fn part(input: &Value) -> Result<BankAllocationPart> {
    Ok(BankAllocationPart {
        account_id: required(input, "account_id")?.to_owned(),
        amount_minor: minor(input, "amount_minor")?,
    })
}

fn parts(input: &Value) -> Result<Vec<BankAllocationPart>> {
    input["parts"]
        .as_array()
        .ok_or(Error::Invalid("Укажите части операции"))?
        .iter()
        .map(part)
        .collect()
}
