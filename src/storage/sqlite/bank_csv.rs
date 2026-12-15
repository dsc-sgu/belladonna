use super::{SqliteStore, upsert_source};
use crate::application::BankEntrySourceView;
use crate::integrations::bank::csv::Supplement;
use crate::{Error, Result};
use serde_json::value::to_raw_value;
use std::collections::HashMap;

impl SqliteStore {
    pub(crate) async fn bank_entry_sources(&self, id: &str) -> Result<Vec<BankEntrySourceView>> {
        Ok(sqlx::query_as(
            "SELECT r.connection_id, r.record_kind AS kind, r.observed_at, r.payload_json AS raw
             FROM source_records r JOIN (
                 SELECT source_record_id FROM statement_entries WHERE entry_id = ?1
                 UNION SELECT source_record_id FROM bank_csv_evidence WHERE bank_entry_id = ?1
             ) sources ON sources.source_record_id = r.id
             ORDER BY r.record_kind, r.observed_at, r.id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn save_bank_csv(
        &self,
        connection: &str,
        statement: &str,
        rows: &[Supplement],
    ) -> Result<()> {
        let mut counts = HashMap::new();
        for row in rows {
            *counts.entry(&row.key).or_insert(0_usize) += 1;
        }
        let mut ambiguous_rows = 0;
        let mut unmatched_rows = 0;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for row in rows {
            if counts[&row.key] > 1 {
                ambiguous_rows += 1;
                continue;
            }
            let candidates: Vec<String> = sqlx::query_scalar(
                "SELECT e.id FROM bank_entries e JOIN statement_entries s ON s.entry_id = e.id
                 WHERE s.statement_id = ?1 AND e.accounting_date = ?2 AND e.currency_code = ?3
                   AND e.signed_amount_minor = ?4 AND (?5 IS NULL OR s.posted_at_local = ?5) LIMIT 2",
            )
            .bind(statement)
            .bind(&row.key.date)
            .bind(row.key.currency)
            .bind(row.key.signed_amount_minor)
            .bind(&row.key.posted_at_local)
            .fetch_all(&mut *tx)
            .await?;
            match candidates.as_slice() {
                [] => unmatched_rows += 1,
                [id] => {
                    let source = upsert_source(
                        &mut tx,
                        connection,
                        "bank_entry_csv",
                        id,
                        &to_raw_value(&row.raw)?,
                    )
                    .await?;
                    sqlx::query(
                        "INSERT INTO bank_csv_evidence(bank_entry_id, source_record_id) VALUES (?, ?)
                         ON CONFLICT DO NOTHING",
                    ).bind(id).bind(source).execute(&mut *tx).await?;
                    sqlx::query(
                        "UPDATE bank_entries SET mcc = COALESCE(mcc, ?),
                             bank_category = COALESCE(?, bank_category, ?) WHERE id = ?",
                    )
                    .bind(&row.mcc)
                    .bind(&row.user_category)
                    .bind(&row.category)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                }
                _ => ambiguous_rows += 1,
            }
        }
        tx.commit().await?;
        if ambiguous_rows > 0 || unmatched_rows > 0 {
            return Err(Error::BankCsvUnmatched {
                ambiguous_rows,
                unmatched_rows,
            });
        }
        Ok(())
    }
}
