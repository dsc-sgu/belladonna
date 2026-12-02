use super::required;
use belladonna::application::{AccountDraft, Application};
use belladonna::{Error, Result};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    if action == "ledger_books" {
        return Ok(serde_json::to_value(app.get_books().await?)?);
    }
    if action == "ledger_create_book" {
        return Ok(serde_json::to_value(
            app.create_book(required(input, "name")?).await?,
        )?);
    }
    if action == "ledger_state" {
        return ledger_state(app, input).await;
    }
    let book = required(input, "book")?;
    match action {
        "ledger_create_account" => {
            let draft = AccountDraft {
                book_id: book.to_owned(),
                name: required(input, "name")?.to_owned(),
                account_type: serde_json::from_value(input["account_type"].clone())?,
                starts_on: required(input, "starts_on")?.to_owned(),
                opening_minor: input["opening_minor"]
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .map(|value| value.trim().parse::<i64>())
                    .transpose()
                    .map_err(|_| Error::Invalid("Укажите остаток целым числом копеек"))?,
            };
            Ok(serde_json::to_value(app.configure_account(draft).await?)?)
        }
        "ledger_archive_account" => {
            app.archive_ledger_account(book, required(input, "account")?)
                .await?;
            Ok(Value::Null)
        }
        "ledger_sources" => Ok(serde_json::to_value(
            app.get_transaction_sources(book, required(input, "transaction")?)
                .await?,
        )?),
        "ledger_reconcile" => {
            let time = app
                .reconcile_bank_posting(
                    book,
                    required(input, "posting")?,
                    required(input, "entry")?,
                )
                .await?;
            Ok(json!({"reconciled_at":time}))
        }
        "ledger_map" => {
            app.map_bank_account(
                book,
                required(input, "bank_account")?,
                required(input, "account")?,
            )
            .await?;
            Ok(Value::Null)
        }
        "ledger_post" => Ok(serde_json::to_value(
            app.post_saved_bank_entries(book, &[required(input, "entry")?.to_owned()])
                .await?,
        )?),
        "ledger_report" => Ok(serde_json::to_value(
            app.get_book_expense_report(book, required(input, "from")?, required(input, "to")?)
                .await?,
        )?),
        _ => Err(Error::Invalid("Неизвестная операция книги")),
    }
}

async fn ledger_state(app: &Application, input: &Value) -> Result<Value> {
    let accounts_and_journal = async {
        if let Some(book) = input["book"].as_str().filter(|book| !book.is_empty()) {
            tokio::try_join!(app.get_ledger_accounts(book, true), app.book_journal(book))
        } else {
            Ok((Vec::new(), Vec::new()))
        }
    };
    let entries = async {
        if let Some(connection) = input["connection"].as_str().filter(|id| !id.is_empty()) {
            app.list_bank_entries_for_connection(connection).await
        } else {
            app.list_bank_entries().await
        }
    };
    let ((accounts, journal), bank_entries) = tokio::try_join!(accounts_and_journal, entries)?;
    Ok(json!({"accounts":accounts, "journal":journal, "bank_entries":bank_entries}))
}
