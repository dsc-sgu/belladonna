use super::Application;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

pub use crate::domain::economy::{ObligationDirection, PaymentDirection};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObligationDraft {
    pub purchase_id: Option<String>,
    pub counterparty_id: String,
    pub direction: ObligationDirection,
    pub currency_code: String,
    pub amount_minor: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaymentDraft {
    pub paid_on: String,
    pub direction: PaymentDirection,
    pub currency_code: String,
    pub amount_minor: i64,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct ObligationView {
    pub id: String,
    pub purchase_id: Option<String>,
    pub counterparty_id: String,
    pub direction: ObligationDirection,
    pub currency_code: String,
    pub principal_minor: i64,
    pub remaining_minor: i64,
    pub revision: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct PaymentView {
    pub id: String,
    pub paid_on: String,
    pub direction: PaymentDirection,
    pub currency_code: String,
    pub amount_minor: i64,
    pub remaining_minor: i64,
    pub revision: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepaymentPart {
    pub obligation_id: String,
    pub obligation_revision: i64,
    pub amount_minor: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementDraft {
    pub command_id: String,
    pub payment_revision: i64,
    pub parts: Vec<RepaymentPart>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SettlementOutcome {
    pub payment_id: String,
    pub payment_revision: i64,
    pub remaining_payment_minor: i64,
    pub obligations: Vec<ObligationView>,
    pub allocation_ids: Vec<String>,
}

fn validate_amount(currency: &str, amount: i64) -> Result<()> {
    if currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) || amount <= 0
    {
        return Err(Error::Invalid(
            "Укажите положительную сумму и трёхбуквенный код валюты",
        ));
    }
    Ok(())
}

impl Application {
    /// Registers a counterparty by its display name.
    ///
    /// # Errors
    /// Returns an error for an empty name or a failed write.
    pub async fn register_counterparty(&self, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("Укажите имя контрагента"));
        }
        self.store.insert_settlement_counterparty(name).await
    }

    /// Records a payable or receivable without creating any postings.
    ///
    /// # Errors
    /// Returns an error for invalid values, unknown references or a failed write.
    pub async fn register_obligation(&self, draft: ObligationDraft) -> Result<ObligationView> {
        validate_amount(&draft.currency_code, draft.amount_minor)?;
        self.store.insert_obligation(draft).await
    }

    /// Reads the current economic obligation and its unspent principal.
    ///
    /// # Errors
    /// Returns an error if the obligation or storage is unavailable.
    pub async fn get_obligation(&self, id: &str) -> Result<ObligationView> {
        self.store.obligation(id).await
    }

    /// Records a manual payment without inferring a funding source or postings.
    ///
    /// # Errors
    /// Returns an error for invalid values or a failed write.
    pub async fn register_payment(&self, draft: PaymentDraft) -> Result<PaymentView> {
        validate_amount(&draft.currency_code, draft.amount_minor)?;
        let format = time::macros::format_description!("[year]-[month]-[day]");
        time::Date::parse(&draft.paid_on, format)
            .map_err(|_| Error::Invalid("Укажите дату в формате ГГГГ-ММ-ДД"))?;
        self.store.insert_payment(draft).await
    }

    /// Confirms repayment of obligations using the unallocated portion of one payment.
    ///
    /// # Errors
    /// Returns an error for stale revisions, incompatible facts, insufficient balances
    /// or a failed write.
    pub async fn confirm_settlement(
        &self,
        id: &str,
        draft: SettlementDraft,
    ) -> Result<SettlementOutcome> {
        if draft.command_id.trim().is_empty()
            || draft.parts.is_empty()
            || draft.parts.iter().any(|part| part.amount_minor <= 0)
        {
            return Err(Error::Invalid(
                "Укажите идентификатор команды и положительные суммы частей",
            ));
        }
        let mut unique = std::collections::BTreeSet::new();
        if !draft
            .parts
            .iter()
            .all(|part| unique.insert(&part.obligation_id))
        {
            return Err(Error::Invalid(
                "Для обязательства укажите одну сумму погашения",
            ));
        }
        self.store.confirm_settlement(id, draft).await
    }
}
