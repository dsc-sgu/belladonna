use super::{SqliteStore, insert_receipt, new_id, upsert_source};
use crate::application::sync::SelectedConnection;
use crate::application::{FnsRecord, FnsSourceRecord};
use crate::integrations::fns::Archive;
use crate::{Error, Result};
use serde_json::{Value, json};
use std::collections::HashSet;

impl SqliteStore {
    pub(crate) async fn last_fns_scan_start(&self, id: &str) -> Result<Option<i64>> {
        // Successful reads from before the checkpoint was introduced covered the entire list.
        Ok(sqlx::query_scalar(
            "SELECT COALESCE(
                (SELECT json_extract(cursor_json, '$.scan_started_at') FROM source_checkpoints WHERE connection_id = ?1),
                (SELECT MAX(r.started_at) FROM sync_run_connections c
                 JOIN sync_runs r ON r.id = c.run_id
                 WHERE c.connection_id = ?1 AND c.read_status = 'succeeded')
            )",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?)
    }

    pub(crate) async fn mark_fns_scan(&self, id: &str, started_at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO source_checkpoints(connection_id, cursor_json) VALUES (?, json_object('scan_started_at', ?))
             ON CONFLICT(connection_id) DO UPDATE SET cursor_json = excluded.cursor_json",
        )
        .bind(id)
        .bind(started_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn replace_fns_session(
        &self,
        id: &str,
        phone: &str,
        reference: Option<&str>,
    ) -> Result<Option<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let previous: Option<String> = sqlx::query_scalar(
            "SELECT credential_ref FROM connections WHERE id = ? AND provider_key = 'fns'
             AND removed_at IS NULL AND json_extract(settings_json, '$.phone') = ?",
        )
        .bind(id)
        .bind(phone)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Invalid(
            "Подключение ФНС изменилось во время синхронизации",
        ))?;
        sqlx::query("UPDATE connections SET credential_ref = ? WHERE id = ?")
            .bind(reference)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(previous)
    }

    pub(crate) async fn insert_live_fns(
        &self,
        name: &str,
        phone: &str,
        reference: Option<&str>,
    ) -> Result<String> {
        let id = new_id();
        sqlx::query("INSERT INTO connections(id, provider_key, name, read_enabled, write_enabled, settings_json, credential_ref)
             VALUES (?, 'fns', ?, 1, 0, ?, ?)")
            .bind(&id).bind(name).bind(json!({"phone": phone}).to_string())
            .bind(reference)
            .execute(&self.pool).await?;
        Ok(id)
    }

    pub(crate) async fn edit_fns_token(
        &self,
        id: &str,
        revision: i64,
        name: &str,
        phone: &str,
        account: &str,
        reference: &str,
    ) -> Result<Option<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let (scope, previous): (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT external_scope_id, credential_ref FROM connections
             WHERE id = ? AND provider_key = 'fns' AND removed_at IS NULL AND config_revision = ?",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Invalid("Настройки подключения уже изменились"))?;
        if scope.as_deref().is_some_and(|scope| scope != account) {
            return Err(Error::AccountMismatch);
        }
        sqlx::query(
            "UPDATE connections SET name = ?, settings_json = json_set(settings_json, '$.phone', ?),
             credential_ref = ?, config_revision = config_revision + 1 WHERE id = ?",
        )
        .bind(name)
        .bind(phone)
        .bind(reference)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(previous)
    }

    pub(crate) async fn confirm_fns_scope(
        &self,
        source: &SelectedConnection,
        account: &str,
        run: &str,
        reuse_session: bool,
    ) -> Result<(String, Option<String>)> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current: (Option<String>, i64) = sqlx::query_as(
            "SELECT external_scope_id, config_revision FROM connections WHERE id = ? AND removed_at IS NULL"
        ).bind(&source.id).fetch_optional(&mut *tx).await?
            .ok_or(Error::Invalid("Подключение ФНС удалено"))?;
        if let (Some(expected), _) = &current {
            if expected != account {
                return Err(Error::AccountMismatch);
            }
            tx.commit().await?;
            return Ok((source.id.clone(), None));
        }
        if current.1 != source.config_revision {
            return Err(Error::Invalid("Настройки изменились во время входа в ФНС"));
        }
        let active: Option<String> = sqlx::query_scalar(
            "SELECT id FROM connections WHERE provider_key = 'fns' AND external_scope_id = ? AND removed_at IS NULL"
        ).bind(account).fetch_optional(&mut *tx).await?;
        if let Some(id) = active {
            return Err(Error::DuplicateAccount(id));
        }
        let archived: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT id, credential_ref FROM connections WHERE provider_key = 'fns' AND external_scope_id = ? AND removed_at IS NOT NULL
             ORDER BY removed_at DESC, id LIMIT 1",
        ).bind(account).fetch_optional(&mut *tx).await?;
        let (id, previous) = if let Some((id, previous)) = archived {
            sqlx::query(
                "UPDATE connections AS previous
                 SET (name, selected, settings_json) = (SELECT name, selected, settings_json FROM connections WHERE id = ?1),
                     credential_ref = CASE WHEN ?3 THEN (SELECT credential_ref FROM connections WHERE id = ?1)
                                           ELSE credential_ref END,
                     removed_at = NULL, config_revision = config_revision + 1
                 WHERE previous.id = ?2",
            ).bind(&source.id).bind(&id).bind(reuse_session).execute(&mut *tx).await?;
            sqlx::query("UPDATE connections SET removed_at = ?, selected = 0, credential_ref = NULL WHERE id = ?")
                .bind(super::timestamp())
                .bind(&source.id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE sync_run_connections SET connection_id = ? WHERE run_id = ? AND connection_id = ?")
                .bind(&id).bind(run).bind(&source.id).execute(&mut *tx).await?;
            let discarded = if reuse_session {
                previous
            } else {
                source.credential_ref.clone()
            };
            (id, discarded)
        } else {
            sqlx::query("UPDATE connections SET external_scope_id = ? WHERE id = ?")
                .bind(account)
                .bind(&source.id)
                .execute(&mut *tx)
                .await?;
            (source.id.clone(), None)
        };
        tx.commit().await?;
        Ok((id, previous))
    }

    pub(crate) async fn known_fns_details(&self, connection: &str) -> Result<HashSet<String>> {
        let keys: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT record_key FROM source_records
             WHERE connection_id = ? AND record_kind = 'receipt_detail'
               AND json_type(payload_json, '$.items') = 'array'",
        )
        .bind(connection)
        .fetch_all(&self.pool)
        .await?;
        Ok(keys.into_iter().collect())
    }

    pub(crate) async fn fns_source_records(&self, id: &str) -> Result<Vec<FnsSourceRecord>> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM connections WHERE id = ? AND provider_key = 'fns')",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        if !exists {
            return Err(Error::Invalid("Подключение ФНС отсутствует"));
        }
        Ok(sqlx::query_as(
            "SELECT record_kind AS kind, record_key AS key, payload_json
             FROM source_records WHERE connection_id = ? ORDER BY id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn save_fns_metadata(&self, id: &str, metadata: &[FnsRecord]) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for entry in metadata {
            upsert_source(&mut tx, id, entry.kind, &entry.key, &entry.json).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn apply_fns_archive(
        &self,
        connection: &str,
        archive: &Archive,
        extra: &[FnsRecord],
    ) -> Result<Value> {
        let receipts = archive.receipts().collect::<Result<Vec<_>>>()?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let scope: String = sqlx::query_scalar(
            "SELECT external_scope_id FROM connections
             WHERE id = ? AND provider_key = 'fns' AND removed_at IS NULL AND external_scope_id IS NOT NULL",
        ).bind(connection).fetch_optional(&mut *tx).await?
            .ok_or(Error::Invalid("Не найдено подтверждённое подключение ФНС"))?;
        if archive.account_id.as_ref().is_some_and(|id| id != &scope) {
            tx.rollback().await?;
            return Err(Error::Invalid("Архив принадлежит другому аккаунту ФНС"));
        }
        for (kind, key, raw) in archive.metadata().chain(
            extra
                .iter()
                .map(|record| (record.kind, record.key.as_str(), record.json.as_ref())),
        ) {
            upsert_source(&mut tx, connection, kind, key, raw).await?;
        }
        let mut applied = 0;
        for receipt in &receipts {
            match insert_receipt(&mut tx, connection, receipt).await {
                Ok(changed) => applied += usize::from(changed),
                Err(error) => {
                    tx.rollback().await?;
                    return Err(error);
                }
            }
        }
        tx.commit().await?;
        Ok(json!({"applied": applied, "unchanged": receipts.len() - applied, "skipped": 0}))
    }
}
