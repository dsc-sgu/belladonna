use super::{Application, fns::SourceFailure, sync::SelectedConnection};
use crate::{Error, Result};
use serde::Serialize;
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct BankEntryView {
    pub id: String,
    pub bank_account_id: String,
    pub external_key: String,
    pub accounting_date: String,
    pub currency_code: String,
    pub signed_amount_minor: i64,
    pub counterparty_name: Option<String>,
}

impl Application {
    /// Configures a read-only local OFX source.
    ///
    /// # Errors
    /// Returns an error if the name, path or database is invalid.
    pub async fn add_ofx_connection(&self, name: &str, path: &Path) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("Укажите название подключения"));
        }
        let path = std::path::absolute(path)?;
        let path = path
            .to_str()
            .ok_or(Error::Invalid("Путь к файлу должен быть в UTF-8"))?;
        self.store.insert_ofx_connection(name, path).await
    }

    /// Lists saved normalized bank entries.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn list_bank_entries(&self) -> Result<Vec<BankEntryView>> {
        self.store.bank_entries().await
    }

    /// Maps the bank account to an active monetary account in the book.
    ///
    /// # Errors
    /// Returns an error if the accounts cannot be mapped or storage fails.
    pub async fn map_bank_account(
        &self,
        book: &str,
        bank_account: &str,
        ledger_account: &str,
    ) -> Result<()> {
        self.store
            .map_bank_account(book, bank_account, ledger_account)
            .await
    }

    /// Posts saved statement entries atomically and returns their transactions in input order.
    ///
    /// # Errors
    /// Returns an error if an entry cannot be posted in the book or storage fails.
    pub async fn post_saved_bank_entries(
        &self,
        book: &str,
        entries: &[String],
    ) -> Result<Vec<String>> {
        self.store.post_saved_bank_entries(book, entries).await
    }

    pub(super) async fn read_ofx(
        &self,
        source: &SelectedConnection,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), SourceFailure> {
        self.import_ofx(source, cancel)
            .await
            .map_err(|error| SourceFailure {
                error,
                applied: false,
            })
    }

    async fn import_ofx(
        &self,
        source: &SelectedConnection,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let path = source.settings_json["ofx_path"]
            .as_str()
            .ok_or(Error::Invalid("Путь выписки OFX отсутствует"))?;
        let text = tokio::select! {
            () = cancel.cancelled() => return Err(Error::Cancelled),
            result = tokio::fs::read_to_string(path) => result?,
        };
        let batch = crate::drivers::ofx::parse(&text)?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        self.store.save_ofx(&source.id, &text, batch).await
    }
}
