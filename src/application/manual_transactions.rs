use super::{Application, PostingDraft, ledger::check_date};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ManualTransactionChange {
    Amend {
        accounting_date: String,
        description: String,
        postings: Vec<PostingDraft>,
    },
    Cancel {
        accounting_date: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManualTransactionChangeDraft {
    pub command_id: String,
    pub expected_revision: i64,
    pub reason: String,
    pub change: ManualTransactionChange,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct ManualTransactionVersion {
    pub revision: i64,
    pub transaction_id: Option<String>,
    pub reversal_id: Option<String>,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct ManualTransactionChangePreview {
    pub revision: i64,
    pub source_transaction_id: String,
    pub reversal_date: String,
    pub reversal_postings: Vec<PostingDraft>,
    pub closed_period_ids: Vec<String>,
}

impl ManualTransactionChangeDraft {
    fn validate(&self) -> Result<()> {
        if self.command_id.trim().is_empty() || self.reason.trim().is_empty() {
            return Err(Error::Invalid("Укажите причину и идентификатор команды"));
        }
        let date = match &self.change {
            ManualTransactionChange::Amend {
                accounting_date, ..
            }
            | ManualTransactionChange::Cancel { accounting_date } => accounting_date,
        };
        check_date(date)
    }
}

impl Application {
    /// Returns the original version and its confirmed changes in order.
    ///
    /// # Errors
    /// Returns an error when the transaction is absent from the book or storage fails.
    pub async fn get_manual_transaction_history(
        &self,
        book: &str,
        transaction: &str,
    ) -> Result<Vec<ManualTransactionVersion>> {
        self.store
            .manual_transaction_history(book, transaction)
            .await
    }

    /// Projects the reversing entry and checks the requested amendment without writing.
    ///
    /// # Errors
    /// Returns an error when the command, revision or proposed postings are invalid.
    pub async fn preview_manual_transaction_change(
        &self,
        book: &str,
        transaction: &str,
        draft: &ManualTransactionChangeDraft,
    ) -> Result<ManualTransactionChangePreview> {
        draft.validate()?;
        self.store
            .preview_manual_transaction_change(book, transaction, draft)
            .await
    }

    /// Records a balanced amendment or cancellation against the current manual version.
    ///
    /// # Errors
    /// Returns an error when the command, revision, accounting periods or new postings are invalid.
    pub async fn change_manual_transaction(
        &self,
        book: &str,
        transaction: &str,
        draft: &ManualTransactionChangeDraft,
    ) -> Result<ManualTransactionVersion> {
        draft.validate()?;
        self.store
            .change_manual_transaction(book, transaction, draft)
            .await
    }
}
