use super::{Application, BankAllocationPart, PostingDraft, bank_allocations::check_parts};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BankRefundDraft {
    pub command_id: String,
    pub original_bank_entry_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refund_document_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_purchase_id: Option<String>,
    pub parts: Vec<BankAllocationPart>,
}

#[derive(Serialize)]
pub struct BankRefundPreview {
    pub accounting_date: String,
    pub original_bank_entry_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refund_document_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_purchase_id: Option<String>,
    pub available_minor: i64,
    pub remaining_minor: i64,
    pub postings: Vec<PostingDraft>,
    pub closed_period_ids: Vec<String>,
}

impl BankRefundDraft {
    fn validate(&self) -> Result<()> {
        if self.command_id.trim().is_empty() || self.parts.is_empty() {
            return Err(Error::Invalid(
                "Укажите идентификатор команды и части возврата",
            ));
        }
        check_parts(&self.parts)
    }
}

impl Application {
    /// Projects the refund on the chosen accounts without changing the book.
    ///
    /// # Errors
    /// Returns an error when the command, basis, accounts or requested amounts are invalid.
    pub async fn preview_bank_refund(
        &self,
        book: &str,
        credit: &str,
        draft: &BankRefundDraft,
    ) -> Result<BankRefundPreview> {
        draft.validate()?;
        self.store.preview_bank_refund(book, credit, draft).await
    }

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
        draft.validate()?;
        self.store.confirm_bank_refund(book, credit, draft).await
    }
}
