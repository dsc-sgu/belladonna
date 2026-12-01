use super::{SqliteStore, new_id, timestamp, upsert_source};
use crate::application::BankEntryView;
use crate::drivers::ofx::{Entry, Statement};
use crate::{Error, Result};
use serde_json::{json, value::to_raw_value};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, Transaction};

impl SqliteStore {
    pub(crate) async fn insert_ofx_connection(&self, name: &str, path: &str) -> Result<String> {
        let id = new_id();
        sqlx::query(
            "INSERT INTO connections(id, provider_key, name, read_enabled, write_enabled, settings_json)
             VALUES (?, 'ofx', ?, 1, 0, ?)",
        ).bind(&id).bind(name).bind(json!({"ofx_path":path}).to_string()).execute(&self.pool).await?;
        Ok(id)
    }

    pub(crate) async fn bank_entries(&self) -> Result<Vec<BankEntryView>> {
        Ok(sqlx::query_as(
            "SELECT id, bank_account_id, external_key, accounting_date, currency_code,
                    signed_amount_minor, counterparty_name
             FROM bank_entries ORDER BY accounting_date, id",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn save_ofx(
        &self,
        connection: &str,
        text: &str,
        batch: Vec<Statement<'_>>,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
        let statement: Option<String> = sqlx::query_scalar(
            "INSERT INTO bank_statements(id, connection_id, file_hash, imported_at)
             VALUES (?, ?, ?, ?) ON CONFLICT(connection_id, file_hash) DO NOTHING RETURNING id",
        )
        .bind(new_id())
        .bind(connection)
        .bind(hash)
        .bind(timestamp())
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(statement) = statement {
            for group in batch {
                let account = save_bank_account(&mut tx, &group.account_key).await?;
                for entry in group.entries {
                    save_bank_entry(
                        &mut tx,
                        connection,
                        &statement,
                        &account,
                        group.currency,
                        &entry,
                    )
                    .await?;
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn save_bank_account(tx: &mut Transaction<'_, Sqlite>, key: &str) -> Result<String> {
    Ok(sqlx::query_scalar(
        "INSERT INTO bank_accounts(id, provider_key, external_account_key)
         VALUES (?, 'ofx', ?) ON CONFLICT(provider_key, external_account_key)
         DO UPDATE SET external_account_key = excluded.external_account_key RETURNING id",
    )
    .bind(new_id())
    .bind(key)
    .fetch_one(&mut **tx)
    .await?)
}

async fn save_bank_entry(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    statement: &str,
    account: &str,
    currency: &str,
    entry: &Entry<'_>,
) -> Result<()> {
    let id: String = sqlx::query_scalar(
        "INSERT INTO bank_entries(id, bank_account_id, external_key, accounting_date,
                                   currency_code, signed_amount_minor, counterparty_name)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(bank_account_id, external_key) DO UPDATE SET
             counterparty_name = COALESCE(bank_entries.counterparty_name, excluded.counterparty_name)
         WHERE bank_entries.accounting_date = excluded.accounting_date
           AND bank_entries.currency_code = excluded.currency_code
           AND bank_entries.signed_amount_minor = excluded.signed_amount_minor
         RETURNING id",
    ).bind(new_id()).bind(account).bind(entry.external_key).bind(&entry.accounting_date)
        .bind(currency).bind(entry.amount_minor).bind(entry.counterparty)
        .fetch_optional(&mut **tx).await?
        .ok_or(Error::Invalid("Сумма или дата строки OFX с тем же FITID изменилась"))?;
    let source_key = serde_json::to_string(&(account, entry.external_key))?;
    let source = upsert_source(
        tx,
        connection,
        "bank_entry",
        &source_key,
        &to_raw_value(entry.raw)?,
    )
    .await?;
    sqlx::query(
        "INSERT INTO statement_entries(statement_id, entry_id, source_record_id) VALUES (?, ?, ?)
         ON CONFLICT(statement_id, entry_id) DO NOTHING",
    )
    .bind(statement)
    .bind(id)
    .bind(source)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
