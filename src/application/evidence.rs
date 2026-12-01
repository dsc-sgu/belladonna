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
    pub items: Vec<ReceiptItemView>,
    pub settlements: Vec<ReceiptSettlementView>,
    pub sources: Vec<DocumentSourceView>,
}

impl Application {
    /// Returns fiscal evidence and the origins from which it was imported.
    ///
    /// # Errors
    /// Returns an error if the receipt is unknown or storage cannot be read.
    pub async fn get_document(&self, id: &str) -> Result<ReceiptDocumentView> {
        self.store.receipt_document(id).await
    }
}
