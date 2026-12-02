use super::{Application, BankAllocationPart, PaymentView, bank_allocations::check_parts};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PaymentFunding {
    Cash,
    Wallet { wallet_name: String },
    Bank { bank_account_id: String },
    ThirdParty { counterparty_id: String },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManualPaymentPostingDraft {
    pub command_id: String,
    pub expected_revision: i64,
    pub money_account_id: String,
    pub parts: Vec<BankAllocationPart>,
}

impl Application {
    /// Returns the manual payment and its remaining economic amount.
    ///
    /// # Errors
    /// Returns an error when the payment is absent or storage cannot be read.
    pub async fn get_payment(&self, payment: &str) -> Result<PaymentView> {
        self.store.payment(payment).await
    }

    /// Returns the funding instrument, if known.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_payment_funding(&self, payment: &str) -> Result<Option<PaymentFunding>> {
        self.store.payment_funding(payment).await
    }

    /// Sets the payment instrument and returns the new revision.
    ///
    /// # Errors
    /// Returns an error for an invalid instrument, stale revision, posted payment or failed write.
    pub async fn set_payment_funding(
        &self,
        payment: &str,
        expected_revision: i64,
        funding: &PaymentFunding,
    ) -> Result<i64> {
        if let PaymentFunding::Wallet { wallet_name } = funding
            && wallet_name.trim().is_empty()
        {
            return Err(Error::Invalid("Укажите название кошелька"));
        }
        self.store
            .set_payment_funding(payment, expected_revision, funding)
            .await
    }

    /// Posts the known owned money side once and classifies the selected parts of the payment.
    ///
    /// # Errors
    /// Returns an error for an unknown funding source, stale revision, invalid parts or failed write.
    pub async fn post_manual_payment(
        &self,
        book: &str,
        payment: &str,
        draft: &ManualPaymentPostingDraft,
    ) -> Result<String> {
        if draft.command_id.trim().is_empty() {
            return Err(Error::Invalid("Укажите идентификатор команды"));
        }
        check_parts(&draft.parts)?;
        self.store.post_manual_payment(book, payment, draft).await
    }
}
