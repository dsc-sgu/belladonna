use super::{RECEIPT_VIEW, SqliteStore};
use crate::application::{ReceiptDocumentView, ReceiptPriceRow};
use crate::{Error, Result};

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

    pub(crate) async fn receipt_price_rows(
        &self,
        product: &str,
        from: &str,
        to: &str,
        baseline: Option<(&str, &str)>,
    ) -> Result<Vec<ReceiptPriceRow>> {
        let (baseline_from, baseline_to) = baseline.unzip();
        Ok(sqlx::query_as(
            "SELECT r.id AS receipt_id, i.position, r.occurred_at, i.amount_minor,
                    i.quantity_decimal,
                    COALESCE(r.item_total_cents = r.reported_total_cents, 0) AS reconciled,
                    substr(r.occurred_at, 1, 10) < ?2 AS in_baseline
             FROM receipt_items i JOIN receipts r ON r.id = i.receipt_id
             JOIN entities document ON document.id = r.id
             WHERE i.title = ?1 AND i.archived_at IS NULL AND document.archived_at IS NULL
               AND r.fiscal_operation = 'sale' AND r.currency_code = 'RUB'
               AND (substr(r.occurred_at, 1, 10) BETWEEN ?2 AND ?3
                    OR substr(r.occurred_at, 1, 10) BETWEEN ?4 AND ?5)
             ORDER BY r.occurred_at, r.id, i.position, i.id",
        )
        .bind(product)
        .bind(from)
        .bind(to)
        .bind(baseline_from)
        .bind(baseline_to)
        .fetch_all(&self.pool)
        .await?)
    }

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
        let shop_counterparty_id = sqlx::query_scalar(
            "SELECT c.counterparty_id FROM receipts r JOIN shop_counterparties c ON c.store_id = r.store_id WHERE r.id = ?",
        ).bind(id).fetch_optional(&mut *tx).await?;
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
            shop_counterparty_id,
            items,
            settlements,
            sources,
        })
    }
}
