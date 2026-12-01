use super::{ExpenseFields, new_id, parse_text, record_change};
use crate::Result;
use crate::application::AnytypeFieldMapping;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};

pub(super) async fn import(
    tx: &mut Transaction<'_, Sqlite>,
    kind: &str,
    existing: Option<&str>,
    fields: &[(&AnytypeFieldMapping, Value)],
) -> Result<Option<String>> {
    let (table, is_store) = match kind {
        "store" => ("stores", true),
        "counterparty" => ("counterparties", false),
        "expense_category" => ("expense_categories", false),
        _ => return Ok(None),
    };
    let old: Option<(String, Option<String>)> = sqlx::query_as(&format!(
        "SELECT name, {} FROM {table} WHERE id = ?",
        if is_store { "address" } else { "NULL" }
    ))
    .bind(existing)
    .fetch_optional(&mut **tx)
    .await?;
    let mut name = old.as_ref().map(|(name, _)| name.clone());
    let mut address = old.as_ref().and_then(|(_, address)| address.clone());
    for (field, value) in fields {
        match field.local_field.as_str() {
            "name" => {
                if let Some(new) = parse_text(value)?.filter(|name| !name.trim().is_empty()) {
                    name = Some(new);
                }
            }
            "address" if is_store => address = parse_text(value)?,
            _ => {}
        }
    }
    let Some(name) = name else { return Ok(None) };
    let id = existing.map_or_else(new_id, str::to_owned);
    if old
        .as_ref()
        .is_some_and(|(previous, location)| previous == &name && location == &address)
    {
        return Ok(Some(id));
    }
    if existing.is_none() {
        sqlx::query("INSERT INTO entities(id, kind) VALUES (?, ?)")
            .bind(&id)
            .bind(kind)
            .execute(&mut **tx)
            .await?;
    }
    if is_store {
        sqlx::query(
            "INSERT INTO stores(id, name, address) VALUES (?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, address = excluded.address",
        )
        .bind(&id)
        .bind(name)
        .bind(address)
        .execute(&mut **tx)
        .await?;
    } else {
        sqlx::query(&format!(
            "INSERT INTO {table}(id, name) VALUES (?, ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name"
        ))
        .bind(&id)
        .bind(name)
        .execute(&mut **tx)
        .await?;
    }
    record_change(tx, &id).await?;
    Ok(Some(id))
}

pub(super) async fn apply_links<'a>(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    expense: &mut ExpenseFields,
    fields: impl Iterator<Item = &'a (&'a AnytypeFieldMapping, Value)>,
) -> Result<()> {
    for (field, value) in fields {
        let (kind, target) = match field.local_field.as_str() {
            "category_id" => ("expense_category", &mut expense.category_id),
            "store_id" if expense.origin_kind == "standalone" => ("store", &mut expense.store_id),
            "counterparty_id" if expense.origin_kind == "standalone" => {
                ("counterparty", &mut expense.counterparty_id)
            }
            _ => continue,
        };
        if value.is_null() || value.as_array().is_some_and(Vec::is_empty) {
            *target = None;
            continue;
        }
        let external = value.as_str().or_else(|| {
            let links = value.as_array()?;
            if let [id] = links.as_slice() {
                id.as_str()
            } else {
                None
            }
        });
        if let Some(external) = external
            && let Some(local) = sqlx::query_scalar(
                "SELECT b.entity_id FROM entity_bindings b JOIN entities e ON e.id = b.entity_id
                 JOIN type_mappings tm ON tm.connection_id = b.connection_id AND tm.external_type = b.external_type
                 WHERE b.connection_id = ? AND b.external_id = ? AND e.kind = ? AND tm.local_type = e.kind
                   AND b.state = 'active' AND e.archived_at IS NULL",
            ).bind(connection).bind(external).bind(kind).fetch_optional(&mut **tx).await?
        {
            *target = Some(local);
        }
    }
    Ok(())
}
