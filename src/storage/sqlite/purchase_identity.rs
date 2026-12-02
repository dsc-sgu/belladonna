use super::{SqliteStore, command_outcomes::CommandOutcome, settlement::check_revision, timestamp};
use crate::application::{
    PurchaseAttributionPart, PurchaseIdentityCandidate, PurchaseIdentityDraft,
};
use crate::{Error, Result};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn purchase_attributions(
        &self,
        id: &str,
    ) -> Result<Vec<PurchaseAttributionPart>> {
        let mut tx = self.pool.begin().await?;
        let id = purchase_root(&mut tx, id).await?;
        let parts = read_attributions(&mut tx, &id).await?;
        tx.commit().await?;
        Ok(parts)
    }

    pub(crate) async fn set_purchase_attributions(
        &self,
        id: &str,
        expected_revision: i64,
        parts: &[PurchaseAttributionPart],
    ) -> Result<i64> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let purchase = active_purchase(&mut tx, id).await?;
        check_revision(id, expected_revision, purchase.revision)?;
        check_attribution_limits(&mut tx, id, parts, purchase.amount_minor).await?;
        sqlx::query("DELETE FROM purchase_attributions WHERE purchase_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for part in parts {
            sqlx::query(
                "INSERT INTO purchase_attributions(purchase_id, receipt_item_id, amount_minor) VALUES (?, ?, ?)",
            ).bind(id).bind(&part.receipt_item_id).bind(part.amount_minor).execute(&mut *tx).await?;
        }
        let revision = sqlx::query_scalar(
            "UPDATE purchases SET revision = revision + 1 WHERE id = ? RETURNING revision",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(revision)
    }

    pub(crate) async fn purchase_identity_candidates(
        &self,
        id: &str,
    ) -> Result<Vec<PurchaseIdentityCandidate>> {
        Ok(sqlx::query_as(
            "SELECT p.id, p.title, p.acquired_on, p.amount_minor, p.currency_code, p.revision
             FROM purchases original JOIN purchases p ON p.id <> original.id
             WHERE original.id = ? AND original.archived_at IS NULL AND p.archived_at IS NULL
               AND p.currency_code IS original.currency_code AND p.amount_minor = original.amount_minor
               AND ABS(julianday(p.acquired_on) - julianday(original.acquired_on)) <= 3
             ORDER BY p.acquired_on DESC, p.id",
        ).bind(id).fetch_all(&self.pool).await?)
    }

    pub(crate) async fn confirm_purchase_identity(
        &self,
        canonical: &str,
        draft: &PurchaseIdentityDraft,
    ) -> Result<String> {
        let command = CommandOutcome::new(
            &draft.command_id,
            "confirm_purchase_identity",
            &(canonical, draft),
        )?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        merge_purchases(&mut tx, canonical, draft).await?;
        command.save(&mut tx, &canonical).await?;
        tx.commit().await?;
        Ok(canonical.to_owned())
    }
}

pub(super) async fn purchase_root(db: &mut SqliteConnection, purchase: &str) -> Result<String> {
    sqlx::query_scalar(
        "SELECT COALESCE(a.canonical_id, p.id) FROM purchases p
         LEFT JOIN purchase_aliases a ON a.alias_id = p.id WHERE p.id = ?",
    )
    .bind(purchase)
    .fetch_optional(db)
    .await?
    .ok_or(Error::Invalid("Покупка не найдена"))
}

async fn active_purchase(db: &mut SqliteConnection, id: &str) -> Result<PurchaseIdentityCandidate> {
    sqlx::query_as(
        "SELECT id, title, acquired_on, amount_minor, currency_code, revision FROM purchases
         WHERE id = ? AND archived_at IS NULL",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or(Error::Invalid("Активная покупка не найдена"))
}

async fn read_attributions(
    db: &mut SqliteConnection,
    id: &str,
) -> Result<Vec<PurchaseAttributionPart>> {
    Ok(sqlx::query_as(
        "SELECT receipt_item_id, amount_minor FROM purchase_attributions WHERE purchase_id = ? ORDER BY receipt_item_id",
    ).bind(id).fetch_all(db).await?)
}

async fn check_attribution_limits(
    db: &mut SqliteConnection,
    purchase: &str,
    parts: &[PurchaseAttributionPart],
    amount: i64,
) -> Result<()> {
    check_total(parts.iter().map(|part| part.amount_minor), amount)?;
    for part in parts {
        let available: Option<i64> = sqlx::query_scalar(
            "SELECT i.amount_minor - COALESCE((
                SELECT SUM(a.amount_minor) FROM purchase_attributions a
                WHERE a.receipt_item_id = i.id AND a.purchase_id <> p.id
                  AND NOT EXISTS (SELECT 1 FROM purchase_aliases alias WHERE alias.alias_id = a.purchase_id)
             ), 0)
             FROM purchases p JOIN receipt_items i ON i.id = ?
             JOIN receipts r ON r.id = i.receipt_id AND r.currency_code = p.currency_code
             JOIN entities document ON document.id = r.id AND document.archived_at IS NULL
             WHERE p.id = ? AND i.archived_at IS NULL
               AND EXISTS (SELECT 1 FROM purchase_evidence e WHERE e.purchase_id = p.id
                           AND (e.receipt_item_id = i.id OR e.receipt_id = i.receipt_id))",
        ).bind(&part.receipt_item_id).bind(purchase).fetch_optional(&mut *db).await?;
        if available.is_none_or(|available| available < part.amount_minor) {
            return Err(Error::Invalid(
                "Позиция не связана с покупкой, имеет другую валюту или исчерпана",
            ));
        }
    }
    Ok(())
}

fn check_total(amounts: impl Iterator<Item = i64>, limit: i64) -> Result<()> {
    let used: i128 = amounts.map(i128::from).sum();
    if used > i128::from(limit) {
        return Err(Error::Invalid("Атрибуция превышает сумму покупки"));
    }
    Ok(())
}

async fn merge_purchases(
    db: &mut SqliteConnection,
    canonical: &str,
    draft: &PurchaseIdentityDraft,
) -> Result<()> {
    let primary = active_purchase(db, canonical).await?;
    let alias = active_purchase(db, &draft.alias_id).await?;
    check_revision(canonical, draft.canonical_revision, primary.revision)?;
    check_revision(&alias.id, draft.alias_revision, alias.revision)?;
    if primary.amount_minor != alias.amount_minor || primary.currency_code != alias.currency_code {
        return Err(Error::Invalid("Суммы или валюты покупок различаются"));
    }
    let settlements_with_both: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT COALESCE(a.canonical_id, o.purchase_id)) FROM obligations o
         JOIN settlement_allocations s ON s.obligation_id = o.id AND s.superseded_at IS NULL
         LEFT JOIN purchase_aliases a ON a.alias_id = o.purchase_id
         WHERE COALESCE(a.canonical_id, o.purchase_id) IN (?, ?)",
    )
    .bind(canonical)
    .bind(&alias.id)
    .fetch_one(&mut *db)
    .await?;
    if settlements_with_both > 1 {
        return Err(Error::Invalid(
            "Сначала согласуйте уже подтверждённые погашения обеих покупок",
        ));
    }
    let all: Vec<i64> = sqlx::query_scalar(
        "SELECT amount_minor FROM purchase_attributions WHERE purchase_id IN (?, ?)",
    )
    .bind(canonical)
    .bind(&alias.id)
    .fetch_all(&mut *db)
    .await?;
    check_total(all.into_iter(), primary.amount_minor)?;
    copy_purchase_facts(db, canonical, &alias.id).await?;
    sqlx::query("UPDATE purchase_aliases SET canonical_id = ? WHERE canonical_id = ?")
        .bind(canonical)
        .bind(&alias.id)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO purchase_aliases(alias_id, canonical_id, confirmed_at) VALUES (?, ?, ?)",
    )
    .bind(&alias.id)
    .bind(canonical)
    .bind(timestamp())
    .execute(&mut *db)
    .await?;
    sqlx::query("UPDATE purchases SET archived_at = ?, revision = revision + 1 WHERE id = ?")
        .bind(timestamp())
        .bind(&alias.id)
        .execute(&mut *db)
        .await?;
    sqlx::query("UPDATE purchases SET revision = revision + 1 WHERE id = ?")
        .bind(canonical)
        .execute(db)
        .await?;
    Ok(())
}

async fn copy_purchase_facts(
    db: &mut SqliteConnection,
    canonical: &str,
    alias: &str,
) -> Result<()> {
    for statement in [
        "INSERT INTO purchase_evidence(purchase_id, receipt_id, receipt_item_id, confirmed_at)
         SELECT ?, receipt_id, receipt_item_id, confirmed_at FROM purchase_evidence WHERE purchase_id = ?
         ON CONFLICT DO NOTHING",
        "INSERT INTO purchase_annotations(purchase_id, label)
         SELECT ?, label FROM purchase_annotations WHERE purchase_id = ? ON CONFLICT DO NOTHING",
        "INSERT INTO purchase_attributions(purchase_id, receipt_item_id, amount_minor)
         SELECT ?, receipt_item_id, amount_minor FROM purchase_attributions WHERE purchase_id = ?
         ON CONFLICT(purchase_id, receipt_item_id) DO UPDATE SET amount_minor = amount_minor + excluded.amount_minor",
    ] {
        sqlx::query(statement).bind(canonical).bind(alias).execute(&mut *db).await?;
    }
    Ok(())
}
