use super::{Application, ExpenseSummary, ReceiptView};
use crate::Result;

impl Application {
    /// Reads the fiscal header and reconciliation state of one active receipt.
    ///
    /// # Errors
    /// Returns an error when the receipt or database is unavailable.
    pub async fn get_receipt(&self, id: &str) -> Result<ReceiptView> {
        self.store.receipt(id).await
    }

    /// Finds active positions with the same amount within three days of a manual expense.
    ///
    /// # Errors
    /// Returns an error when the history cannot be read.
    pub async fn find_expense_matches(&self, manual: &str) -> Result<Vec<ExpenseSummary>> {
        self.store.find_expense_matches(manual).await
    }

    /// Confirms a pair and preserves both records and their provenance.
    ///
    /// # Errors
    /// Returns an error when either record is inactive, the pair conflicts, or storage fails.
    pub async fn confirm_expense_match(&self, manual: &str, position: &str) -> Result<()> {
        self.store.confirm_expense_match(manual, position).await
    }
}
