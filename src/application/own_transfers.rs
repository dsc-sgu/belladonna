use super::{Application, BankAllocationPart};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnTransferDraft {
    pub command_id: String,
    pub incoming_entry_id: Option<String>,
    pub principal_minor: i64,
    pub fee: Option<BankAllocationPart>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct OwnTransferView {
    pub outgoing_transaction_id: String,
    pub incoming_transaction_id: Option<String>,
    pub transit_account_id: String,
    pub principal_minor: i64,
    pub fee_account_id: Option<String>,
    pub fee_minor: i64,
    pub incoming_entry_id: Option<String>,
}

impl Application {
    /// Confirms a transfer between own accounts and adds the credit leg when available.
    ///
    /// # Errors
    /// Returns an error when the command, legs, period, amount or fee account is invalid.
    pub async fn confirm_own_transfer(
        &self,
        book: &str,
        outgoing: &str,
        draft: &OwnTransferDraft,
    ) -> Result<OwnTransferView> {
        if draft.command_id.trim().is_empty()
            || draft.principal_minor <= 0
            || draft.fee.as_ref().is_some_and(|fee| fee.amount_minor <= 0)
            || draft.incoming_entry_id.as_deref() == Some(outgoing)
        {
            return Err(Error::Invalid(
                "Укажите сумму, разные стороны перевода и допустимую комиссию",
            ));
        }
        self.store.confirm_own_transfer(book, outgoing, draft).await
    }

    /// Returns the last confirmed state of the transfer from its debit entry.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_own_transfer(
        &self,
        book: &str,
        outgoing: &str,
    ) -> Result<Option<OwnTransferView>> {
        self.store.own_transfer(book, outgoing).await
    }
}
