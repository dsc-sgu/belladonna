use super::Application;
use crate::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum BankManualDecision {
    Correct,
    Separate,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct BankManualMatch {
    pub bank_entry_id: String,
    pub manual_transaction_id: String,
    pub money_account_id: String,
    pub currency_code: String,
    pub manual_date: String,
    pub statement_date: String,
    pub manual_signed_minor: i64,
    pub statement_signed_minor: i64,
    pub decision: Option<BankManualDecision>,
}

impl Application {
    /// Lists unresolved same-account candidates for the selected statement entry.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn list_bank_manual_matches(
        &self,
        book: &str,
        entry: &str,
    ) -> Result<Vec<BankManualMatch>> {
        self.store.pending_bank_manual_matches(book, entry).await
    }

    /// Compares the selected statement entry and a two-line manual payment on the mapped account.
    ///
    /// # Errors
    /// Returns an error when the pair cannot be compared or storage fails.
    pub async fn preview_bank_manual_match(
        &self,
        book: &str,
        entry: &str,
        transaction: &str,
    ) -> Result<BankManualMatch> {
        self.store
            .preview_bank_manual_match(book, entry, transaction)
            .await
    }

    /// Records a separate operation decision or replaces the effect of the selected manual payment.
    ///
    /// # Errors
    /// Returns an error when the pair changed, periods are closed or storage fails.
    pub async fn confirm_bank_manual_match(
        &self,
        book: &str,
        entry: &str,
        transaction: &str,
        decision: BankManualDecision,
    ) -> Result<Option<String>> {
        self.store
            .confirm_bank_manual_match(book, entry, transaction, decision)
            .await
    }
}
