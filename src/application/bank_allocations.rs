use super::{Application, ledger::check_date};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct BankAllocationPart {
    pub account_id: String,
    pub amount_minor: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BankAllocationDraft {
    pub command_id: String,
    pub expected_revision: i64,
    pub confirmed_on: String,
    pub parts: Vec<BankAllocationPart>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BankAllocationOutcome {
    pub revision: i64,
    pub transaction_id: Option<String>,
    pub accounting_date: String,
    pub confirmed_on: String,
    pub unallocated_minor: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct BankAllocationVersion {
    pub revision: i64,
    pub transaction_id: Option<String>,
    pub confirmed_on: String,
    pub confirmed_at: i64,
    #[sqlx(skip)]
    pub parts: Vec<BankAllocationPart>,
}

impl Application {
    /// Reads confirmed allocation versions and their parts in revision order.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_bank_allocation_history(
        &self,
        book: &str,
        entry: &str,
    ) -> Result<Vec<BankAllocationVersion>> {
        self.store.bank_allocation_history(book, entry).await
    }

    /// Recognizes the confirmed allocation of a posted bank payment at its accounting date.
    ///
    /// # Errors
    /// Returns an error when the command, account, period or allocation amount is invalid.
    pub async fn confirm_bank_allocation(
        &self,
        book: &str,
        entry: &str,
        draft: &BankAllocationDraft,
    ) -> Result<BankAllocationOutcome> {
        check_date(&draft.confirmed_on)?;
        if draft.command_id.trim().is_empty() || draft.expected_revision < 0 {
            return Err(Error::Invalid(
                "Укажите идентификатор команды и версию разнесения",
            ));
        }
        if draft.parts.is_empty() && draft.expected_revision == 0 {
            return Err(Error::Invalid("Укажите части разнесения"));
        }
        check_parts(&draft.parts)?;
        self.store.confirm_bank_allocation(book, entry, draft).await
    }
}

pub(super) fn check_parts(parts: &[BankAllocationPart]) -> Result<()> {
    let mut accounts = BTreeSet::new();
    if parts
        .iter()
        .any(|part| part.amount_minor <= 0 || !accounts.insert(&part.account_id))
    {
        return Err(Error::Invalid(
            "Укажите положительные суммы и неповторяющиеся счета",
        ));
    }
    Ok(())
}
