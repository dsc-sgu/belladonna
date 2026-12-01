use super::{SqliteStore, record_change, timestamp};
use crate::application::ExpenseSummary;
use crate::{Error, Result};

impl SqliteStore {
    pub(crate) async fn find_expense_matches(&self, manual: &str) -> Result<Vec<ExpenseSummary>> {
        Ok(sqlx::query_as(
            "SELECT p.id, p.receipt_id, p.expense_date, p.title, p.amount_cents, c.name AS category, p.note
             FROM expenses m JOIN entities me ON me.id = m.id
             JOIN expenses p ON p.amount_cents = m.amount_cents
             JOIN entities pe ON pe.id = p.id LEFT JOIN expense_categories c ON c.id = p.category_id
             WHERE m.id = ?1 AND m.origin_kind = 'standalone' AND p.origin_kind = 'receipt_item'
               AND me.archived_at IS NULL AND pe.archived_at IS NULL
               AND ABS(julianday(p.expense_date) - julianday(m.expense_date)) <= 3
               AND NOT EXISTS (SELECT 1 FROM expense_matches match
                   WHERE match.confirmed_at IS NOT NULL AND (match.manual_expense_id = m.id OR match.receipt_item_id = p.id))
             ORDER BY ABS(julianday(p.expense_date) - julianday(m.expense_date)), p.id",
        ).bind(manual).fetch_all(&self.pool).await?)
    }

    pub(crate) async fn confirm_expense_match(&self, manual: &str, position: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM expenses m JOIN entities me ON me.id = m.id
              JOIN expenses p ON p.id = ?2 JOIN entities pe ON pe.id = p.id
              WHERE m.id = ?1 AND m.origin_kind = 'standalone' AND p.origin_kind = 'receipt_item'
                AND me.archived_at IS NULL AND pe.archived_at IS NULL)",
        )
        .bind(manual)
        .bind(position)
        .fetch_one(&mut *tx)
        .await?;
        if !valid {
            return Err(Error::Invalid(
                "Выберите действующую ручную трату и позицию чека",
            ));
        }
        let existing: Vec<(String, String)> = sqlx::query_as(
            "SELECT manual_expense_id, receipt_item_id FROM expense_matches
             WHERE confirmed_at IS NOT NULL AND (manual_expense_id = ? OR receipt_item_id = ?)",
        )
        .bind(manual)
        .bind(position)
        .fetch_all(&mut *tx)
        .await?;
        if let Some((manual_id, position_id)) = existing.first() {
            return if manual_id == manual && position_id == position {
                tx.commit().await?;
                Ok(())
            } else {
                Err(Error::Invalid("Одна из трат уже сопоставлена"))
            };
        }
        sqlx::query(
            "INSERT INTO expense_matches(manual_expense_id, receipt_item_id, confirmed_at) VALUES (?, ?, ?)
             ON CONFLICT(manual_expense_id, receipt_item_id) DO UPDATE SET confirmed_at = excluded.confirmed_at",
        ).bind(manual).bind(position).bind(timestamp()).execute(&mut *tx).await?;
        record_change(&mut tx, manual).await?;
        record_change(&mut tx, position).await?;
        tx.commit().await?;
        Ok(())
    }
}
