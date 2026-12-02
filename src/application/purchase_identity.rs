use super::Application;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct PurchaseAttributionPart {
    pub receipt_item_id: String,
    pub amount_minor: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct PurchaseIdentityCandidate {
    pub id: String,
    pub title: String,
    pub acquired_on: String,
    pub amount_minor: i64,
    pub currency_code: Option<String>,
    pub revision: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PurchaseIdentityDraft {
    pub command_id: String,
    pub alias_id: String,
    pub canonical_revision: i64,
    pub alias_revision: i64,
}

impl Application {
    /// Returns attributed amounts per receipt item for the purchase or one of its aliases.
    ///
    /// # Errors
    /// Returns an error when the purchase is missing or storage cannot be read.
    pub async fn get_purchase_attributions(
        &self,
        id: &str,
    ) -> Result<Vec<PurchaseAttributionPart>> {
        self.store.purchase_attributions(id).await
    }

    /// Replaces the attributed amounts while respecting each item and purchase limit.
    ///
    /// # Errors
    /// Returns an error for invalid parts, stale revision, an unavailable purchase or failed write.
    pub async fn set_purchase_attributions(
        &self,
        id: &str,
        expected_revision: i64,
        parts: &[PurchaseAttributionPart],
    ) -> Result<i64> {
        let mut items = std::collections::BTreeSet::new();
        if parts
            .iter()
            .any(|part| part.amount_minor <= 0 || !items.insert(&part.receipt_item_id))
        {
            return Err(Error::Invalid(
                "Укажите положительные суммы и неповторяющиеся позиции чека",
            ));
        }
        self.store
            .set_purchase_attributions(id, expected_revision, parts)
            .await
    }

    /// Finds similar active purchases for explicit identity review.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_purchase_identity_candidates(
        &self,
        id: &str,
    ) -> Result<Vec<PurchaseIdentityCandidate>> {
        self.store.purchase_identity_candidates(id).await
    }

    /// Confirms that two recorded purchases represent the same acquisition.
    ///
    /// # Errors
    /// Returns an error for incompatible purchases, stale revisions, a conflict or failed write.
    pub async fn confirm_purchase_identity(
        &self,
        canonical: &str,
        draft: &PurchaseIdentityDraft,
    ) -> Result<String> {
        if draft.command_id.trim().is_empty() || draft.alias_id == canonical {
            return Err(Error::Invalid(
                "Укажите идентификатор команды и две разные покупки",
            ));
        }
        self.store.confirm_purchase_identity(canonical, draft).await
    }
}
