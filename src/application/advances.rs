use super::{Application, ObligationView, PaymentDirection, ledger::check_date};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdvanceReserveDraft {
    pub command_id: String,
    pub payment_revision: i64,
    pub counterparty_id: String,
    pub amount_minor: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recognition: Option<AdvanceReserveRecognition>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdvanceReserveRecognition {
    pub book_id: String,
    pub account_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdvanceApplicationDraft {
    pub command_id: String,
    pub advance_revision: i64,
    pub obligation_id: String,
    pub obligation_revision: i64,
    pub amount_minor: i64,
    pub applied_on: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recognition_account_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdvanceRefundDraft {
    pub command_id: String,
    pub advance_revision: i64,
    pub refund_payment_id: String,
    pub refund_payment_revision: i64,
    pub amount_minor: i64,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct AdvanceView {
    pub id: String,
    pub payment_id: String,
    pub counterparty_id: String,
    pub direction: PaymentDirection,
    pub paid_on: String,
    pub currency_code: String,
    pub amount_minor: i64,
    pub remaining_minor: i64,
    pub revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance_account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reserve_transaction_id: Option<String>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AdvanceOutcome {
    pub advance: AdvanceView,
    pub obligation: Option<ObligationView>,
    pub allocation_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transaction_id: Option<String>,
}

impl Application {
    /// Lists reserved advances and their current balances.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_advances(&self) -> Result<Vec<AdvanceView>> {
        self.store.advances().await
    }

    /// Returns the advance and its unused balance.
    ///
    /// # Errors
    /// Returns an error when the advance is missing or storage cannot be read.
    pub async fn get_advance(&self, id: &str) -> Result<AdvanceView> {
        self.store.advance(id).await
    }

    /// Reserves part of the original payment as an advance.
    ///
    /// # Errors
    /// Returns an error for an invalid amount, stale revision, exhausted payment or failed write.
    pub async fn reserve_advance(
        &self,
        payment: &str,
        draft: &AdvanceReserveDraft,
    ) -> Result<AdvanceView> {
        check_command(&draft.command_id, draft.amount_minor)?;
        self.store.reserve_advance(payment, draft).await
    }

    /// Uses an existing advance to settle a matching obligation.
    ///
    /// # Errors
    /// Returns an error for unequal parties, directions, currencies, stale revisions or exhausted balances.
    pub async fn apply_advance(
        &self,
        advance: &str,
        draft: &AdvanceApplicationDraft,
    ) -> Result<AdvanceOutcome> {
        check_command(&draft.command_id, draft.amount_minor)?;
        check_date(&draft.applied_on)?;
        self.store.apply_advance(advance, draft).await
    }

    /// Records a refund against the unused advance and the confirmed reverse payment.
    ///
    /// # Errors
    /// Returns an error when the return payment, revisions or balances are incompatible.
    pub async fn refund_advance(
        &self,
        advance: &str,
        draft: &AdvanceRefundDraft,
    ) -> Result<AdvanceOutcome> {
        check_command(&draft.command_id, draft.amount_minor)?;
        self.store.refund_advance(advance, draft).await
    }
}

fn check_command(id: &str, amount: i64) -> Result<()> {
    if id.trim().is_empty() || amount <= 0 {
        return Err(Error::Invalid(
            "Укажите положительную сумму и идентификатор команды",
        ));
    }
    Ok(())
}
