use super::{SqliteStore, new_id};
use crate::Result;
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};

pub(super) async fn populate_plan_projection(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    from: Option<i64>,
    is_initial: bool,
    through: Option<i64>,
    projection: &mut Value,
) -> Result<()> {
    for (name, query) in [
        (
            "stores",
            "SELECT id, name, address FROM stores JOIN entities USING(id) WHERE archived_at IS NULL",
        ),
        (
            "categories",
            "SELECT id, name, NULL AS address FROM expense_categories JOIN entities USING(id) WHERE archived_at IS NULL",
        ),
        (
            "counterparties",
            "SELECT id, name, NULL AS address FROM counterparties JOIN entities USING(id) WHERE archived_at IS NULL",
        ),
    ] {
        let rows: Vec<DirectoryEntry> = sqlx::query_as(query).fetch_all(&mut **tx).await?;
        projection[name] = serde_json::to_value(rows)?;
    }
    let bindings: Vec<BindingEntry> = sqlx::query_as(
        "SELECT entity_id, external_type, external_id, state, last_synced_fields_json AS fields
         FROM entity_bindings WHERE connection_id = ? ORDER BY external_type, external_id",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    projection["bindings"] = serde_json::to_value(bindings)?;
    let archived: Vec<String> = sqlx::query_scalar(
        "SELECT entity_id FROM entity_bindings b JOIN entities e ON e.id = b.entity_id
         JOIN expenses ex ON ex.id = b.entity_id
         WHERE b.connection_id = ? AND b.state = 'active' AND e.archived_at IS NOT NULL
           AND e.merged_into_id IS NULL AND ex.origin_kind = 'standalone'",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    projection["archived_expenses"] = serde_json::to_value(archived)?;
    if !is_initial && !requires_refresh(tx, id, from, through).await? {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT COALESCE(e.merged_into_id, ch.entity_id, b.entity_id)
             FROM change_log ch LEFT JOIN entities e ON e.id = ch.entity_id
             LEFT JOIN entity_bindings b ON b.id = ch.binding_id
             WHERE ch.seq > COALESCE(?1, 0) AND ch.seq <= ?2
               AND (ch.destination_connection_id IS NULL OR ch.destination_connection_id = ?3)
               AND COALESCE(e.merged_into_id, ch.entity_id, b.entity_id) IS NOT NULL",
        )
        .bind(from)
        .bind(through)
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
        projection["affected"] = serde_json::to_value(ids)?;
    }
    Ok(())
}

async fn requires_refresh(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    from: Option<i64>,
    through: Option<i64>,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM change_log WHERE operation = 'refresh_destination'
         AND destination_connection_id = ?1 AND seq > COALESCE(?2, 0) AND seq <= ?3)",
    )
    .bind(id)
    .bind(from)
    .bind(through)
    .fetch_one(&mut **tx)
    .await?)
}

#[derive(serde::Serialize, sqlx::FromRow)]
struct DirectoryEntry {
    id: String,
    name: String,
    address: Option<String>,
}

#[derive(serde::Serialize, sqlx::FromRow)]
struct BindingEntry {
    entity_id: String,
    external_type: String,
    external_id: String,
    state: String,
    fields: Option<sqlx::types::Json<Value>>,
}

#[derive(Deserialize)]
struct ConfirmedBinding {
    entity_id: String,
    external_type: String,
    external_id: String,
    fields: serde_json::Map<String, Value>,
    archived: Option<bool>,
}

impl SqliteStore {
    pub(super) async fn record_anytype_binding(
        tx: &mut Transaction<'_, Sqlite>,
        connection: &str,
        ack: &Value,
    ) -> Result<()> {
        let Some(fields) = ack.get("binding") else {
            return Ok(());
        };
        let binding: ConfirmedBinding = serde_json::from_value(fields.clone())?;
        let mut current: sqlx::types::Json<serde_json::Map<String, Value>> = sqlx::query_scalar(
            "SELECT COALESCE(last_synced_fields_json, '{}') FROM entity_bindings
             WHERE connection_id = ? AND external_type = ? AND external_id = ?",
        )
        .bind(connection)
        .bind(&binding.external_type)
        .bind(&binding.external_id)
        .fetch_optional(&mut **tx)
        .await?
        .unwrap_or_default();
        current.0.extend(binding.fields);
        sqlx::query(
            "INSERT INTO entity_bindings(id, connection_id, external_type, external_id, entity_id, last_synced_fields_json, state)
             VALUES (?, ?, ?, ?, (SELECT COALESCE(merged_into_id, id) FROM entities WHERE id = ?), ?, ?)
             ON CONFLICT(connection_id, external_type, external_id)
             DO UPDATE SET entity_id = excluded.entity_id, last_synced_fields_json = excluded.last_synced_fields_json,
                 state = CASE WHEN excluded.state = 'archived' THEN 'archived' ELSE entity_bindings.state END"
        ).bind(new_id()).bind(connection).bind(binding.external_type).bind(binding.external_id).bind(binding.entity_id)
            .bind(serde_json::to_string(&current.0)?).bind(if binding.archived == Some(true) { "archived" } else { "active" }).execute(&mut **tx).await?;
        Ok(())
    }
}
