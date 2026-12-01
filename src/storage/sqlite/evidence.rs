use super::{RECEIPT_VIEW, SqliteStore};
use crate::application::ReceiptDocumentView;
use crate::{Error, Result};

impl SqliteStore {
    pub(crate) async fn receipt_document(&self, id: &str) -> Result<ReceiptDocumentView> {
        let mut tx = self.pool.begin().await?;
        let receipt = sqlx::query_as(RECEIPT_VIEW)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::Invalid("Чек не найден"))?;
        let currency_code = sqlx::query_scalar("SELECT currency_code FROM receipts WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        let items = sqlx::query_as(
            "SELECT id, position, title, amount_minor, quantity_decimal, unit_price_minor
             FROM receipt_items WHERE receipt_id = ? AND archived_at IS NULL ORDER BY position, id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let settlements = sqlx::query_as(
            "SELECT method, amount_minor FROM receipt_settlements WHERE receipt_id = ? ORDER BY method",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let sources = sqlx::query_as(
            "SELECT source.connection_id, source.record_kind AS kind,
                    source.record_key AS external_key, source.observed_at
             FROM source_entity_links AS link JOIN source_records AS source ON source.id = link.source_record_id
             WHERE link.entity_id = ? AND source.record_kind IN ('receipt_header', 'receipt_detail')
             ORDER BY source.connection_id, source.record_kind, source.record_key, source.observed_at, source.id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ReceiptDocumentView {
            receipt,
            currency_code,
            items,
            settlements,
            sources,
        })
    }
}
