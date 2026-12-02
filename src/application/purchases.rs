use super::Application;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PurchaseDraft {
    pub title: String,
    pub acquired_on: String,
    pub amount_minor: i64,
    pub currency_code: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum PurchaseEvidence {
    Receipt(String),
    ReceiptItem(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PurchaseEvidenceDraft {
    pub expected_revision: i64,
    pub evidence: Vec<PurchaseEvidence>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct PurchaseView {
    pub id: String,
    pub title: String,
    pub acquired_on: String,
    pub amount_minor: i64,
    pub currency_code: Option<String>,
    pub revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<i64>,
    #[sqlx(skip)]
    pub evidence: Vec<PurchaseEvidence>,
}

impl Application {
    /// Records an acquisition with no implied payment or postings.
    ///
    /// # Errors
    /// Returns an error for invalid values or a failed write.
    pub async fn record_purchase(&self, mut draft: PurchaseDraft) -> Result<PurchaseView> {
        draft.title = draft.title.trim().to_owned();
        if draft.title.is_empty() || draft.amount_minor < 0 {
            return Err(Error::Invalid(
                "Укажите название и неотрицательную сумму покупки",
            ));
        }
        let format = time::macros::format_description!("[year]-[month]-[day]");
        time::Date::parse(&draft.acquired_on, format)
            .map_err(|_| Error::Invalid("Укажите дату в формате ГГГГ-ММ-ДД"))?;
        if draft.currency_code.as_ref().is_some_and(|code| {
            code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_uppercase())
        }) {
            return Err(Error::Invalid("Укажите трёхбуквенный код валюты"));
        }
        self.store.insert_purchase(draft).await
    }

    /// Returns the active purchase history and its confirmed evidence.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_purchase_history(&self) -> Result<Vec<PurchaseView>> {
        self.store.purchase_history(false).await
    }

    /// Returns one acquisition with its evidence, including archived acquisitions.
    ///
    /// # Errors
    /// Returns an error if the purchase is absent or storage cannot be read.
    pub async fn get_purchase(&self, id: &str) -> Result<PurchaseView> {
        self.store.purchase(id).await
    }

    /// Returns archived acquisitions and their evidence.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_archived_purchases(&self) -> Result<Vec<PurchaseView>> {
        self.store.purchase_history(true).await
    }

    /// Archives the selected revision, keeping the acquisition's stable ID and links.
    ///
    /// # Errors
    /// Returns an error for an unknown purchase, stale revision or failed write.
    pub async fn archive_purchase(&self, id: &str, expected_revision: i64) -> Result<()> {
        self.store.archive_purchase(id, expected_revision).await
    }

    /// Adds the confirmed evidence as a single update to the purchase.
    ///
    /// # Errors
    /// Returns an error for missing evidence, a stale revision or a failed write.
    pub async fn confirm_evidence_links(
        &self,
        id: &str,
        draft: PurchaseEvidenceDraft,
    ) -> Result<PurchaseView> {
        if draft.evidence.is_empty() {
            return Err(Error::Invalid("Выберите документы или позиции чека"));
        }
        self.store.link_purchase_evidence(id, draft).await
    }
}
