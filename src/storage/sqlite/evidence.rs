use super::{RECEIPT_VIEW, SqliteStore};
use crate::application::{ReceiptDocumentView, ReceiptItemView};
use crate::drivers::fns::document_fields;
use crate::{Error, Result};
use serde_json::Value;

impl SqliteStore {
    pub(crate) async fn link_receipt_shop_counterparty(
        &self,
        id: &str,
        counterparty: &str,
    ) -> Result<()> {
        let rows = sqlx::query(
            "INSERT INTO shop_counterparties(store_id, counterparty_id, confirmed_at)
             SELECT r.store_id, c.id, ? FROM receipts r
             JOIN entities document ON document.id = r.id AND document.archived_at IS NULL
             JOIN stores s ON s.id = r.store_id
             JOIN counterparties c ON c.id = ?
             JOIN entities party ON party.id = c.id AND party.archived_at IS NULL
             WHERE r.id = ? ON CONFLICT(store_id) DO UPDATE SET
                 counterparty_id = excluded.counterparty_id, confirmed_at = excluded.confirmed_at",
        )
        .bind(super::timestamp())
        .bind(counterparty)
        .bind(id)
        .execute(&self.pool)
        .await?;
        if rows.rows_affected() != 1 {
            return Err(Error::Invalid(
                "Укажите подтверждённого контрагента и чек с торговой точкой",
            ));
        }
        Ok(())
    }

    pub(crate) async fn receipt_document(&self, id: &str) -> Result<ReceiptDocumentView> {
        let mut tx = self.pool.begin().await?;
        let receipt = sqlx::query_as(RECEIPT_VIEW)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::Invalid("Чек не найден"))?;
        let (currency_code, detail, header): (Option<String>, Option<sqlx::types::Json<Value>>, Option<sqlx::types::Json<Value>>) = sqlx::query_as(
            "SELECT r.currency_code, r.fiscal_json,
                    (SELECT s.payload_json FROM source_entity_links l JOIN source_records s ON s.id=l.source_record_id
                     WHERE l.entity_id=r.id AND s.record_kind='receipt_header' ORDER BY s.observed_at DESC, s.id DESC LIMIT 1)
             FROM receipts r WHERE r.id=?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        let shop_counterparty_id = sqlx::query_scalar(
            "SELECT c.counterparty_id FROM receipts r JOIN shop_counterparties c ON c.store_id = r.store_id WHERE r.id = ?",
        ).bind(id).fetch_optional(&mut *tx).await?;
        let mut items: Vec<ReceiptItemView> = sqlx::query_as(
            "SELECT id, position, title, amount_minor, quantity_decimal, unit_price_minor
             FROM receipt_items WHERE receipt_id = ? AND archived_at IS NULL ORDER BY position, id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let fiscal = document_fields(detail.as_deref(), header.as_deref(), &mut items);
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
            fiscal,
            receipt,
            currency_code,
            shop_counterparty_id,
            items,
            settlements,
            sources,
        })
    }
}
