use super::{SqliteStore, new_id, timestamp};
use crate::application::ConnectionSettings;
#[cfg(feature = "anytype")]
use crate::application::{AnytypeDraft, SavedConnection};
use crate::{Error, Result};
#[cfg(feature = "anytype")]
use serde_json::json;
#[cfg(feature = "anytype")]
use sqlx::{Sqlite, Transaction};

impl SqliteStore {
    pub(crate) async fn connection_settings(&self, id: &str) -> Result<ConnectionSettings> {
        sqlx::query_as(
            "SELECT id AS connection_id, name, provider_key, config_revision,
                    read_enabled AS read, write_enabled AS write,
                    credential_ref IS NOT NULL AS has_secret, settings_json AS settings
             FROM connections WHERE id = ? AND removed_at IS NULL AND (? OR provider_key <> 'anytype')",
        )
        .bind(id).bind(cfg!(feature = "anytype"))
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::Invalid("Подключение не найдено"))
    }

    pub(crate) async fn remove_connection(&self, id: &str) -> Result<()> {
        let changed = sqlx::query(
            "UPDATE connections SET removed_at = ?, selected = 0, config_revision = config_revision + 1
             WHERE id = ? AND removed_at IS NULL AND (? OR provider_key <> 'anytype')"
        ).bind(timestamp()).bind(id).bind(cfg!(feature = "anytype")).execute(&self.pool).await?;
        if changed.rows_affected() != 1 {
            return Err(Error::Invalid("Подключение не найдено"));
        }
        Ok(())
    }

    #[cfg(feature = "anytype")]
    pub(crate) async fn anytype_credential(&self, id: &str) -> Result<(String, String)> {
        sqlx::query_as(
            "SELECT json_extract(settings_json, '$.base_url'), credential_ref
             FROM connections WHERE id = ? AND provider_key = 'anytype'
               AND removed_at IS NULL AND credential_ref IS NOT NULL",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::SecretUnavailable)
    }

    #[cfg(feature = "anytype")]
    pub(crate) async fn save_anytype(
        &self,
        draft: &AnytypeDraft,
        base: &str,
        reference: &str,
    ) -> Result<SavedConnection> {
        let scope = format!("{base}#{}", draft.space_id);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let (original, mut selected) = if let Some(id) = &draft.id {
            let current: (String, bool) = sqlx::query_as(
                "SELECT external_scope_id, selected FROM connections WHERE id = ? AND provider_key = 'anytype'
                   AND config_revision = ? AND removed_at IS NULL"
            ).bind(id).bind(draft.expected_revision).fetch_optional(&mut *tx).await?
                .ok_or(Error::Invalid("Настройки подключения уже изменились"))?;
            (Some(current.0), current.1)
        } else {
            (None, false)
        };
        let id = if original.as_deref() == Some(&scope) {
            draft
                .id
                .clone()
                .ok_or(Error::Invalid("Подключение не найдено"))?
        } else {
            let active: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM connections WHERE provider_key = 'anytype' AND external_scope_id = ? AND removed_at IS NULL)"
            ).bind(&scope).fetch_one(&mut *tx).await?;
            if active {
                return Err(Error::Invalid("Пространство Anytype уже подключено"));
            }
            if let Some(old) = &draft.id {
                sqlx::query("UPDATE connections SET removed_at = ?, selected = 0 WHERE id = ?")
                    .bind(timestamp())
                    .bind(old)
                    .execute(&mut *tx)
                    .await?;
            } else {
                selected = false;
            }
            sqlx::query_scalar::<_, String>(
                "SELECT id FROM connections WHERE provider_key = 'anytype' AND external_scope_id = ? AND removed_at IS NOT NULL
                 ORDER BY removed_at DESC LIMIT 1"
            ).bind(&scope).fetch_optional(&mut *tx).await?.unwrap_or_else(new_id)
        };
        let settings =
            json!({"base_url": base, "space_id": draft.space_id, "mappings": draft.mappings})
                .to_string();
        let revision: i64 = sqlx::query_scalar(
            "INSERT INTO connections(id, provider_key, name, external_scope_id, read_enabled, write_enabled, selected, settings_json, credential_ref)
             VALUES (?, 'anytype', ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, read_enabled = excluded.read_enabled,
                 write_enabled = excluded.write_enabled, settings_json = excluded.settings_json,
                 credential_ref = excluded.credential_ref, config_revision = connections.config_revision + 1,
                 removed_at = NULL, selected = excluded.selected
             RETURNING config_revision"
        ).bind(&id).bind(&draft.name).bind(scope).bind(draft.read).bind(draft.write).bind(selected)
            .bind(settings).bind(reference).fetch_one(&mut *tx).await?;
        store_mappings(&mut tx, &id, draft).await?;
        if revision > 1 {
            sqlx::query(
                "INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
                 VALUES ('refresh_destination', ?, ?, '{}')"
            ).bind(&id).bind(timestamp()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(SavedConnection {
            connection_id: id,
            config_revision: revision,
        })
    }
}

#[cfg(feature = "anytype")]
async fn store_mappings(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    draft: &AnytypeDraft,
) -> Result<()> {
    sqlx::query("DELETE FROM type_mappings WHERE connection_id = ?")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    for mapping in &draft.mappings {
        // Ledger mappings live in connection settings. The legacy tables still serve expense imports.
        if crate::application::connections::is_ledger_anytype_type(&mapping.local_type) {
            continue;
        }
        let mapping_id = new_id();
        sqlx::query("INSERT INTO type_mappings(id, connection_id, local_type, external_type) VALUES (?, ?, ?, ?)")
            .bind(&mapping_id).bind(id).bind(&mapping.local_type).bind(&mapping.external_type)
            .execute(&mut **tx).await?;
        for field in &mapping.fields {
            let conversion = field
                .conversion
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            sqlx::query(
                "INSERT INTO field_mappings(type_mapping_id, local_field, external_field, direction, conversion_json)
                 VALUES (?, ?, ?, ?, ?)"
            ).bind(&mapping_id).bind(&field.local_field).bind(&field.external_field)
                .bind(field.direction.as_str()).bind(conversion).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

impl SqliteStore {
    pub(crate) async fn edit_local_connection(
        &self,
        id: &str,
        name: &str,
        provider: &str,
        settings: &serde_json::Value,
        revision: i64,
    ) -> Result<i64> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let output = settings["output"].as_str().filter(|_| provider == "json");
        let current: (Option<String>, bool) = sqlx::query_as(
            "SELECT external_scope_id, selected FROM connections
             WHERE id = ? AND provider_key = ? AND config_revision = ? AND removed_at IS NULL",
        )
        .bind(id)
        .bind(provider)
        .bind(revision)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Invalid("Настройки подключения уже изменились"))?;
        let revision = if output.is_some() && output != current.0.as_deref() {
            sqlx::query("UPDATE connections SET removed_at = ?, selected = 0 WHERE id = ?")
                .bind(timestamp())
                .bind(id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "INSERT INTO connections(id, provider_key, name, external_scope_id, read_enabled, write_enabled, selected, settings_json)
                 VALUES (?, 'json', ?, ?, 0, 1, ?, ?)")
                .bind(new_id()).bind(name).bind(output).bind(current.1).bind(settings.to_string())
                .execute(&mut *tx).await?;
            1
        } else {
            sqlx::query_scalar(
                "UPDATE connections SET name = ?, settings_json = ?, config_revision = config_revision + 1
                 WHERE id = ? RETURNING config_revision",
            ).bind(name).bind(settings.to_string()).bind(id).fetch_one(&mut *tx).await?
        };
        tx.commit().await?;
        Ok(revision)
    }
}
