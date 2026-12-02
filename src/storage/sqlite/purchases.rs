use super::{SqliteStore, new_id, settlement::check_revision, timestamp};
use crate::application::{PurchaseDraft, PurchaseEvidence, PurchaseEvidenceDraft, PurchaseView};
use crate::{Error, Result};
use sqlx::{Sqlite, Transaction};
use std::collections::BTreeMap;

const PURCHASE_COLUMNS: &str =
    "id, title, acquired_on, amount_minor, currency_code, revision, archived_at";

impl SqliteStore {
    pub(crate) async fn insert_purchase(&self, draft: PurchaseDraft) -> Result<PurchaseView> {
        let query = format!(
            "INSERT INTO purchases(id, title, acquired_on, amount_minor, currency_code)
             VALUES (?, ?, ?, ?, ?) RETURNING {PURCHASE_COLUMNS}"
        );
        Ok(sqlx::query_as(&query)
            .bind(new_id())
            .bind(draft.title)
            .bind(draft.acquired_on)
            .bind(draft.amount_minor)
            .bind(draft.currency_code)
            .fetch_one(&self.pool)
            .await?)
    }

    pub(crate) async fn purchase_history(&self, archived: bool) -> Result<Vec<PurchaseView>> {
        let mut tx = self.pool.begin().await?;
        let query = format!(
            "SELECT {PURCHASE_COLUMNS} FROM purchases WHERE (archived_at IS NOT NULL) = ? ORDER BY acquired_on DESC, id"
        );
        let mut purchases: Vec<PurchaseView> = sqlx::query_as(&query)
            .bind(archived)
            .fetch_all(&mut *tx)
            .await?;
        let links = sqlx::query_as(
            "SELECT evidence.purchase_id, evidence.receipt_id, evidence.receipt_item_id
             FROM purchase_evidence AS evidence
             JOIN purchases ON purchases.id = evidence.purchase_id
             WHERE (purchases.archived_at IS NOT NULL) = ?
             ORDER BY evidence.purchase_id, evidence.rowid",
        )
        .bind(archived)
        .fetch_all(&mut *tx)
        .await?;
        let mut by_purchase: BTreeMap<String, Vec<PurchaseEvidence>> = BTreeMap::new();
        for (purchase_id, receipt, item) in links {
            by_purchase
                .entry(purchase_id)
                .or_default()
                .push(decode_evidence(receipt, item)?);
        }
        for purchase in &mut purchases {
            purchase.evidence = by_purchase.remove(&purchase.id).unwrap_or_default();
        }
        tx.commit().await?;
        Ok(purchases)
    }

    pub(crate) async fn purchase(&self, id: &str) -> Result<PurchaseView> {
        let mut tx = self.pool.begin().await?;
        let query = format!("SELECT {PURCHASE_COLUMNS} FROM purchases WHERE id = ?");
        let mut purchase: PurchaseView = sqlx::query_as(&query)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::Invalid("Покупка не найдена"))?;
        purchase.evidence = read_evidence(&mut tx, id).await?;
        tx.commit().await?;
        Ok(purchase)
    }

    pub(crate) async fn archive_purchase(&self, id: &str, expected_revision: i64) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let (revision, archived_at): (i64, Option<i64>) =
            sqlx::query_as("SELECT revision, archived_at FROM purchases WHERE id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Error::Invalid("Покупка не найдена"))?;
        check_revision(id, expected_revision, revision)?;
        if archived_at.is_none() {
            sqlx::query(
                "UPDATE purchases SET archived_at = ?, revision = revision + 1 WHERE id = ?",
            )
            .bind(timestamp())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn link_purchase_evidence(
        &self,
        id: &str,
        draft: PurchaseEvidenceDraft,
    ) -> Result<PurchaseView> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let query = format!(
            "SELECT {PURCHASE_COLUMNS} FROM purchases WHERE id = ? AND archived_at IS NULL"
        );
        let mut purchase: PurchaseView = sqlx::query_as(&query)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::Invalid("Покупка не найдена"))?;
        if purchase.revision != draft.expected_revision {
            return Err(Error::RevisionConflict {
                entity_id: id.to_owned(),
                expected_revision: draft.expected_revision,
                current_revision: purchase.revision,
            });
        }
        purchase.evidence = read_evidence(&mut tx, id).await?;
        let previous_count = purchase.evidence.len();
        for link in draft.evidence {
            if purchase.evidence.contains(&link) {
                continue;
            }
            insert_evidence(&mut tx, id, &link).await?;
            purchase.evidence.push(link);
        }
        if purchase.evidence.len() != previous_count {
            purchase.revision = sqlx::query_scalar(
                "UPDATE purchases SET revision = revision + 1 WHERE id = ? RETURNING revision",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(purchase)
    }
}

async fn read_evidence(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
) -> Result<Vec<PurchaseEvidence>> {
    let rows = sqlx::query_as(
        "SELECT receipt_id, receipt_item_id FROM purchase_evidence WHERE purchase_id = ? ORDER BY rowid",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter()
        .map(|(receipt, item)| decode_evidence(receipt, item))
        .collect()
}

fn decode_evidence(receipt: Option<String>, item: Option<String>) -> Result<PurchaseEvidence> {
    match (receipt, item) {
        (Some(id), None) => Ok(PurchaseEvidence::Receipt(id)),
        (None, Some(id)) => Ok(PurchaseEvidence::ReceiptItem(id)),
        _ => Err(Error::Invalid("Некорректная ссылка на свидетельство")),
    }
}

async fn insert_evidence(
    tx: &mut Transaction<'_, Sqlite>,
    purchase: &str,
    evidence: &PurchaseEvidence,
) -> Result<()> {
    let (query, evidence_id) = match evidence {
        PurchaseEvidence::Receipt(id) => (
            "INSERT INTO purchase_evidence(purchase_id, receipt_id, confirmed_at)
             SELECT ?, receipts.id, ? FROM receipts JOIN entities USING(id)
             WHERE receipts.id = ? AND entities.archived_at IS NULL",
            id,
        ),
        PurchaseEvidence::ReceiptItem(id) => (
            "INSERT INTO purchase_evidence(purchase_id, receipt_item_id, confirmed_at)
             SELECT ?, item.id, ? FROM receipt_items AS item JOIN entities ON entities.id = item.receipt_id
             WHERE item.id = ? AND item.archived_at IS NULL AND entities.archived_at IS NULL",
            id,
        ),
    };
    let inserted = sqlx::query(query)
        .bind(purchase)
        .bind(timestamp())
        .bind(evidence_id)
        .execute(&mut **tx)
        .await?;
    if inserted.rows_affected() != 1 {
        return Err(Error::Invalid("Свидетельство недоступно"));
    }
    Ok(())
}
