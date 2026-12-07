use super::{SqliteStore, settlement::check_revision};
#[cfg(feature = "anytype")]
use crate::application::AnytypeMapping;
use crate::application::TransactionDescriptionConflict;
#[cfg(feature = "anytype")]
use crate::drivers::anytype::reader::RemoteObject;
use crate::{Error, Result};
#[cfg(feature = "anytype")]
use serde_json::{Value, value::RawValue};
use sqlx::SqliteConnection;
#[cfg(feature = "anytype")]
use std::collections::BTreeSet;

impl SqliteStore {
    #[cfg(feature = "anytype")]
    pub(crate) async fn assign_transaction_description_owner(
        &self,
        id: &str,
        connection: &str,
    ) -> Result<()> {
        let changed = sqlx::query(
            "INSERT INTO transaction_description_owners(transaction_id, connection_id)
             SELECT b.transaction_id, c.id FROM anytype_ledger_bindings b
             JOIN connections c ON c.id = b.connection_id
             WHERE b.transaction_id = ? AND c.id = ? AND c.removed_at IS NULL AND c.read_enabled
               AND EXISTS(SELECT 1 FROM json_each(c.settings_json, '$.mappings') m
                    JOIN json_each(m.value, '$.fields') f
                    WHERE m.value ->> '$.local_type' = 'ledger_transaction'
                      AND m.value ->> '$.external_type' = b.external_type
                      AND f.value ->> '$.local_field' = 'description'
                      AND f.value ->> '$.direction' IN ('import', 'both'))
             ON CONFLICT(transaction_id) DO UPDATE SET connection_id = excluded.connection_id",
        )
        .bind(id)
        .bind(connection)
        .execute(&self.pool)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(Error::Invalid(
                "Подключение не настроено на чтение описания этой транзакции",
            ));
        }
        Ok(())
    }

    pub(crate) async fn update_transaction_description(
        &self,
        book: &str,
        id: &str,
        expected_revision: i64,
        description: &str,
    ) -> Result<i64> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let revision: i64 = sqlx::query_scalar(
            "SELECT revision FROM ledger_transactions WHERE book_id = ? AND id = ?",
        )
        .bind(book)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Invalid("Транзакция не найдена в книге"))?;
        check_revision(id, expected_revision, revision)?;
        let revision = save_description(&mut tx, id, description).await?;
        tx.commit().await?;
        Ok(revision)
    }

    pub(crate) async fn transaction_description_conflicts(
        &self,
        id: &str,
    ) -> Result<Vec<TransactionDescriptionConflict>> {
        Ok(sqlx::query_as(
            "SELECT transaction_id, connection_id, local_description, remote_description, previous_description, reason
             FROM transaction_description_conflicts WHERE transaction_id = ? ORDER BY connection_id",
        ).bind(id).fetch_all(&self.pool).await?)
    }

    #[cfg(feature = "anytype")]
    pub(crate) async fn import_ledger_descriptions(
        &self,
        connection: &str,
        mapping: &AnytypeMapping,
        rows: &[(RemoteObject, &RawValue)],
    ) -> Result<Result<()>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut transaction_ids = Vec::new();
        let mut ignored_fields = BTreeSet::new();
        for (remote, _) in rows {
            let Some(bound) =
                description_binding(&mut tx, connection, &mapping.external_type, &remote.id)
                    .await?
            else {
                continue;
            };
            for field in &mapping.fields {
                if field.local_field == "description" && field.direction.imports() {
                    if apply_remote_description(
                        &mut tx,
                        connection,
                        &bound,
                        remote,
                        &field.external_field,
                    )
                    .await?
                    {
                        transaction_ids.push(bound.transaction_id.clone());
                    }
                } else if matches!(
                    field.local_field.as_str(),
                    "accounting_date" | "currency_code"
                ) && let (Some(value), Some(before)) = (
                    remote.properties.get(&field.external_field),
                    bound.fields.get(&field.external_field),
                ) && value != before
                {
                    ignored_fields.insert(field.local_field.clone());
                }
            }
        }
        tx.commit().await?;
        if transaction_ids.is_empty() && ignored_fields.is_empty() {
            Ok(Ok(()))
        } else {
            Ok(Err(Error::AnytypeLedgerImportIssues {
                transaction_ids,
                ignored_fields: ignored_fields.into_iter().collect(),
            }))
        }
    }
}

#[cfg(feature = "anytype")]
#[derive(sqlx::FromRow)]
struct DescriptionBinding {
    external_type: String,
    transaction_id: String,
    description: String,
    owner: Option<String>,
    fields: sqlx::types::Json<Value>,
}

#[cfg(feature = "anytype")]
async fn description_binding(
    db: &mut SqliteConnection,
    connection: &str,
    kind: &str,
    external_id: &str,
) -> Result<Option<DescriptionBinding>> {
    Ok(sqlx::query_as(
        "SELECT b.external_type, b.transaction_id, t.description, o.connection_id AS owner,
                b.last_synced_fields_json AS fields
         FROM anytype_ledger_bindings b JOIN ledger_transactions t ON t.id = b.transaction_id
         LEFT JOIN transaction_description_owners o ON o.transaction_id = t.id
         WHERE b.connection_id = ? AND b.external_type = ? AND b.external_id = ?",
    )
    .bind(connection)
    .bind(kind)
    .bind(external_id)
    .fetch_optional(db)
    .await?)
}

#[cfg(feature = "anytype")]
async fn apply_remote_description(
    db: &mut SqliteConnection,
    connection: &str,
    bound: &DescriptionBinding,
    remote: &RemoteObject,
    external_field: &str,
) -> Result<bool> {
    let incoming = if external_field == "name" {
        remote.name.as_deref()
    } else {
        match remote.properties.get(external_field) {
            Some(Value::String(value)) => Some(value.as_str()),
            Some(Value::Null) => Some(""),
            Some(_) => return Err(Error::Invalid("Описание Anytype должно быть текстом")),
            None => None,
        }
    };
    let Some(incoming) = incoming else {
        return Ok(false);
    };
    let previous = bound.fields.get(external_field).and_then(Value::as_str);
    let id = &bound.transaction_id;
    if previous != Some(incoming) && incoming != bound.description {
        let reason = if bound.owner.as_deref() != Some(connection) {
            Some("owner")
        } else if previous.is_some_and(|previous| previous != bound.description) {
            Some("revision")
        } else {
            None
        };
        if let Some(reason) = reason {
            sqlx::query(
                "INSERT INTO transaction_description_conflicts(transaction_id, connection_id,
                         local_description, remote_description, previous_description, reason)
                 VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(transaction_id, connection_id) DO UPDATE SET
                    local_description = excluded.local_description, remote_description = excluded.remote_description,
                    previous_description = excluded.previous_description, reason = excluded.reason",
            ).bind(id).bind(connection).bind(&bound.description).bind(incoming).bind(previous)
                .bind(reason).execute(db).await?;
            return Ok(true);
        }
        save_description(db, id, incoming).await?;
    }
    sqlx::query("DELETE FROM transaction_description_conflicts WHERE transaction_id = ? AND connection_id = ?")
        .bind(id).bind(connection).execute(&mut *db).await?;
    if previous != Some(incoming) {
        sqlx::query(
            "UPDATE anytype_ledger_bindings SET last_synced_fields_json = json_patch(last_synced_fields_json, json_object(?, ?))
             WHERE connection_id = ? AND external_type = ? AND transaction_id = ?",
        ).bind(external_field).bind(incoming).bind(connection).bind(&bound.external_type).bind(id)
            .execute(db).await?;
    }
    Ok(false)
}

async fn save_description(db: &mut SqliteConnection, id: &str, value: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "UPDATE ledger_transactions SET description = ?1, revision = revision + (description <> ?1)
         WHERE id = ?2 RETURNING revision",
    )
    .bind(value)
    .bind(id)
    .fetch_one(db)
    .await?)
}
