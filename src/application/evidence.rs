use super::{Application, ReceiptView};
use crate::Result;
use serde::Serialize;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct ReceiptItemView {
    pub id: String,
    pub position: i64,
    pub title: String,
    pub amount_minor: i64,
    pub quantity_decimal: Option<String>,
    pub unit_price_minor: Option<i64>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct ReceiptSettlementView {
    pub method: String,
    pub amount_minor: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct DocumentSourceView {
    pub connection_id: String,
    pub kind: String,
    pub external_key: String,
    pub observed_at: i64,
}

#[derive(Serialize)]
pub struct ReceiptDocumentView {
    pub receipt: ReceiptView,
    pub currency_code: Option<String>,
    pub shop_counterparty_id: Option<String>,
    pub items: Vec<ReceiptItemView>,
    pub settlements: Vec<ReceiptSettlementView>,
    pub sources: Vec<DocumentSourceView>,
}

impl Application {
    /// Confirms a counterparty for the location identified in the receipt.
    ///
    /// # Errors
    /// Returns an error if the location or counterparty cannot be used or the write fails.
    pub async fn link_receipt_shop_counterparty(
        &self,
        receipt: &str,
        counterparty: &str,
    ) -> Result<()> {
        self.store
            .link_receipt_shop_counterparty(receipt, counterparty)
            .await
    }

    /// Returns fiscal evidence and the origins from which it was imported.
    ///
    /// # Errors
    /// Returns an error if the receipt is unknown or storage cannot be read.
    pub async fn get_document(&self, id: &str) -> Result<ReceiptDocumentView> {
        self.store.receipt_document(id).await
    }
}
