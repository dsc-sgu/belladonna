use super::{Application, BankAllocationPart, bank_allocations::check_parts};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BankRefundDraft {
    pub command_id: String,
    pub original_bank_entry_id: Option<String>,
    pub parts: Vec<BankAllocationPart>,
}

impl Application {
    /// Recognizes the selected refund amounts at the date of the bank credit.
    ///
    /// # Errors
    /// Returns an error when the command, basis, accounts, amount or accounting period are invalid.
    pub async fn confirm_bank_refund(
        &self,
        book: &str,
        credit: &str,
        draft: &BankRefundDraft,
    ) -> Result<String> {
        if draft.command_id.trim().is_empty() || draft.parts.is_empty() {
            return Err(Error::Invalid(
                "Укажите идентификатор команды и части возврата",
            ));
        }
        check_parts(&draft.parts)?;
        self.store.confirm_bank_refund(book, credit, draft).await
    }
}
