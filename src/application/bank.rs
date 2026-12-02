use super::{Application, fns::SourceFailure, ledger::check_date, sync::SelectedConnection};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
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
    pub bank_card_id: Option<String>,
    pub card_origin: Option<super::BankCardOrigin>,
}

#[derive(Debug, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct BankPostingSource {
    pub posting_id: String,
    #[sqlx(flatten)]
    pub entry: BankEntryView,
    pub reconciled_at: Option<i64>,
    pub original_manual_transaction_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtendAccountHistoryDraft {
    pub command_id: String,
    pub expected_starts_on: String,
    pub starts_on: String,
    pub bank_entry_ids: Vec<String>,
}

impl ExtendAccountHistoryDraft {
    fn validate(&self) -> Result<()> {
        check_date(&self.expected_starts_on)?;
        check_date(&self.starts_on)?;
        if self.starts_on >= self.expected_starts_on || self.command_id.trim().is_empty() {
            return Err(Error::Invalid(
                "Укажите более раннюю дату начала и идентификатор команды",
            ));
        }
        let unique: std::collections::BTreeSet<_> = self.bank_entry_ids.iter().collect();
        if unique.len() != self.bank_entry_ids.len() || unique.is_empty() {
            return Err(Error::Invalid("Выберите неповторяющиеся строки выписки"));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AccountHistoryPreview {
    pub previous_opening_minor: i64,
    pub new_opening_minor: i64,
    pub closed_period_ids: Vec<String>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AccountHistoryExtension {
    pub preview: AccountHistoryPreview,
    pub previous_opening_transaction_id: Option<String>,
    pub opening_transaction_id: Option<String>,
    pub opening_reversal_id: Option<String>,
    pub bank_transaction_ids: Vec<String>,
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
        let path = normalize_ofx_path(path)?;
        self.store.insert_ofx_connection(name, &path).await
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

    /// Reads the bank evidence and reconciliation state attached to a book transaction.
    ///
    /// # Errors
    /// Returns an error when the transaction is absent from the book or storage fails.
    pub async fn get_transaction_sources(
        &self,
        book: &str,
        transaction: &str,
    ) -> Result<Vec<BankPostingSource>> {
        self.store.transaction_bank_sources(book, transaction).await
    }

    /// Records reconciliation against the linked statement entry and returns its timestamp.
    ///
    /// # Errors
    /// Returns an error when the source does not match the posting or storage fails.
    pub async fn reconcile_bank_posting(
        &self,
        book: &str,
        posting: &str,
        entry: &str,
    ) -> Result<i64> {
        self.store
            .reconcile_bank_posting(book, posting, entry)
            .await
    }

    /// Computes the opening balance after including the selected early statement entries.
    ///
    /// # Errors
    /// Returns an error when the request is stale or the entries cannot be used.
    pub async fn preview_account_history_extension(
        &self,
        account: &str,
        draft: &ExtendAccountHistoryDraft,
    ) -> Result<AccountHistoryPreview> {
        draft.validate()?;
        self.store
            .preview_account_history_extension(account, draft)
            .await
    }

    /// Extends the monetary account history and posts the chosen early entries in one commit.
    ///
    /// # Errors
    /// Returns an error for a stale request, closed periods, invalid entries or failed write.
    pub async fn extend_account_history(
        &self,
        account: &str,
        draft: &ExtendAccountHistoryDraft,
    ) -> Result<AccountHistoryExtension> {
        draft.validate()?;
        self.store.extend_account_history(account, draft).await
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

pub(super) fn normalize_ofx_path(path: &Path) -> Result<String> {
    if path.as_os_str().is_empty() {
        return Err(Error::Invalid("Выберите файл выписки OFX"));
    }
    std::path::absolute(path)?
        .into_os_string()
        .into_string()
        .map_err(|_| Error::Invalid("Путь к файлу должен быть в UTF-8"))
}
