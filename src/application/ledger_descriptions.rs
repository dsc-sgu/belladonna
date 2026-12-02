use super::Application;
use crate::Result;
use serde::Serialize;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct TransactionDescriptionConflict {
    pub transaction_id: String,
    pub connection_id: String,
    pub local_description: String,
    pub remote_description: String,
    pub previous_description: Option<String>,
    pub reason: String,
}

impl Application {
    /// Updates the description while preserving the transaction and its postings.
    ///
    /// # Errors
    /// Returns an error when the transaction, revision or write is invalid.
    pub async fn update_transaction_description(
        &self,
        book: &str,
        transaction: &str,
        expected_revision: i64,
        description: &str,
    ) -> Result<i64> {
        self.store
            .update_transaction_description(
                book,
                transaction,
                expected_revision,
                description.trim(),
            )
            .await
    }

    /// Lists unresolved incoming changes to the chosen transaction's description.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_transaction_description_conflicts(
        &self,
        transaction: &str,
    ) -> Result<Vec<TransactionDescriptionConflict>> {
        self.store
            .transaction_description_conflicts(transaction)
            .await
    }
}
