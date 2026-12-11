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
    #[sqlx(skip)]
    pub fiscal: ReceiptItemFiscalView,
}

/// Дополнительные реквизиты ФНС. Коды берутся из документа, не из классификатора приложения.
#[derive(Default, Debug, Serialize)]
pub struct ReceiptItemFiscalView {
    pub unit: Option<String>,
    pub quantity_measure_code: Option<i64>,
    pub payment_type_code: Option<i64>,
    pub product_type_code: Option<i64>,
    pub supplier_inn: Option<String>,
    pub supplier_name: Option<String>,
    pub gtin: Option<String>,
    pub vat_code: Option<i64>,
    pub vat_amount_minor: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ReceiptFiscalView {
    pub retail_place: Option<String>,
    pub correction_type: Option<i64>,
    pub correction_document_date: Option<String>,
    /// Сообщённые реквизиты, а не подтверждённый ключ для объединения документов.
    pub reported_drive_number: Option<String>,
    pub reported_document_number: Option<String>,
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
    pub fiscal: ReceiptFiscalView,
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
