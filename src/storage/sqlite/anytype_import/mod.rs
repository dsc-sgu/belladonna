mod directory;

use super::{SqliteStore, new_id, record_change, upsert_source};
use crate::application::{AnytypeFieldMapping, AnytypeMapping};
use crate::domain::MoneyCents;
use crate::integrations::anytype::reader::RemoteObject;
use crate::{Error, Result};
use serde_json::{Map, Value, value::RawValue};
use sqlx::{Sqlite, Transaction};

#[derive(sqlx::FromRow)]
struct LocalBinding {
    entity_id: String,
    state: String,
    fields: Option<sqlx::types::Json<Map<String, Value>>>,
}

impl SqliteStore {
    pub(crate) async fn import_anytype_page(
        &self,
        connection: &str,
        rule: &AnytypeMapping,
        rows: &[(RemoteObject, &RawValue)],
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for (remote, raw) in rows {
            if let Err(error) = apply_object(&mut tx, connection, rule, remote, raw).await {
                tx.rollback().await?;
                return Err(error);
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn apply_object(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    rule: &AnytypeMapping,
    remote: &RemoteObject,
    raw: &RawValue,
) -> Result<()> {
    let source = upsert_source(tx, connection, "anytype", &remote.id, raw).await?;
    if rule.local_type == "receipt" {
        return Ok(());
    }
    let previous: Option<LocalBinding> = sqlx::query_as(
        "SELECT entity_id, state, last_synced_fields_json AS fields FROM entity_bindings
         WHERE connection_id = ? AND external_type = ? AND external_id = ?",
    )
    .bind(connection)
    .bind(&rule.external_type)
    .bind(&remote.id)
    .fetch_optional(&mut **tx)
    .await?;
    let fields = mapped_fields(rule, remote);
    if previous
        .as_ref()
        .is_some_and(|binding| binding.state != "active")
    {
        return Ok(());
    }

    let mut baseline = previous
        .as_ref()
        .and_then(|binding| binding.fields.as_ref())
        .map_or_else(Map::new, |fields| fields.0.clone());
    let id = if rule.local_type == "expense" {
        if let Some(binding) = previous {
            let permitted = owned_fields(tx, connection, &binding.entity_id, &fields).await?;
            update_expense(tx, connection, &binding.entity_id, &permitted, &baseline).await?;
            binding.entity_id
        } else {
            let Some(id) = insert_expense(tx, connection, &fields, rule).await? else {
                return Ok(());
            };
            id
        }
    } else {
        let Some(id) = directory::import(
            tx,
            &rule.local_type,
            previous.as_ref().map(|b| b.entity_id.as_str()),
            &fields,
        )
        .await?
        else {
            return Ok(());
        };
        id
    };
    for (field, value) in fields {
        baseline.insert(field.external_field.clone(), value);
    }
    sqlx::query(
        "INSERT INTO entity_bindings(id, connection_id, external_type, external_id, entity_id, last_synced_fields_json)
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(connection_id, external_type, external_id)
         DO UPDATE SET last_synced_fields_json = excluded.last_synced_fields_json",
    ).bind(new_id()).bind(connection).bind(&rule.external_type).bind(&remote.id).bind(&id)
        .bind(Value::Object(baseline).to_string()).execute(&mut **tx).await?;
    sqlx::query("INSERT INTO source_entity_links(source_record_id, entity_id) VALUES (?, ?) ON CONFLICT DO NOTHING")
        .bind(source).bind(id).execute(&mut **tx).await?;
    Ok(())
}

fn mapped_fields<'a>(
    rule: &'a AnytypeMapping,
    remote: &RemoteObject,
) -> Vec<(&'a AnytypeFieldMapping, Value)> {
    rule.fields
        .iter()
        .filter(|field| field.direction.imports())
        .filter_map(|field| {
            let key = &field.external_field;
            let value = remote.properties.get(key).cloned().or_else(|| {
                if key == "name" {
                    remote.name.clone().map(Value::String)
                } else {
                    None
                }
            })?;
            Some((field, value))
        })
        .collect()
}

async fn owned_fields<'a>(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    id: &str,
    fields: &'a [(&AnytypeFieldMapping, Value)],
) -> Result<Vec<&'a (&'a AnytypeFieldMapping, Value)>> {
    let allowed: Vec<String> = sqlx::query_scalar(
        "SELECT field_key FROM entity_field_owners WHERE entity_id = ? AND connection_id = ?",
    )
    .bind(id)
    .bind(connection)
    .fetch_all(&mut **tx)
    .await?;
    Ok(fields
        .iter()
        .filter(|(field, _)| allowed.contains(&field.local_field))
        .collect())
}

#[derive(Clone, PartialEq, sqlx::FromRow)]
struct ExpenseFields {
    title: String,
    expense_date: String,
    amount_cents: i64,
    note: Option<String>,
    billing_from: Option<String>,
    billing_to: Option<String>,
    origin_kind: String,
    category_id: Option<String>,
    store_id: Option<String>,
    counterparty_id: Option<String>,
}

impl ExpenseFields {
    fn new(amount_cents: i64) -> Self {
        Self {
            title: "Трата Anytype".to_owned(),
            expense_date: time::OffsetDateTime::now_utc().date().to_string(),
            amount_cents,
            note: None,
            billing_from: None,
            billing_to: None,
            origin_kind: "standalone".to_owned(),
            category_id: None,
            store_id: None,
            counterparty_id: None,
        }
    }

    fn patch<'a>(
        &mut self,
        fields: impl Iterator<Item = &'a (&'a AnytypeFieldMapping, Value)>,
    ) -> Result<()> {
        let mut period = (self.billing_from.clone(), self.billing_to.clone());
        for (field, value) in fields {
            match field.local_field.as_str() {
                "note" => self.note = parse_text(value)?,
                key if self.origin_kind == "standalone" => match key {
                    "title" => {
                        if let Some(title) =
                            parse_text(value)?.filter(|title| !title.trim().is_empty())
                        {
                            self.title = title;
                        }
                    }
                    "expense_date" => {
                        if let Some(date) = parse_date(value)? {
                            self.expense_date = date;
                        }
                    }
                    "amount_cents" if !value.is_null() => {
                        self.amount_cents = parse_amount(field, value)?;
                    }
                    "billing_from" => period.0 = parse_date(value)?,
                    "billing_to" => period.1 = parse_date(value)?,
                    _ => {}
                },
                _ => {}
            }
        }
        if matches!(&period, (None, None))
            || matches!(&period, (Some(from), Some(to)) if from <= to)
        {
            (self.billing_from, self.billing_to) = period;
        }
        Ok(())
    }
}

async fn insert_expense(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    fields: &[(&AnytypeFieldMapping, Value)],
    mapping: &AnytypeMapping,
) -> Result<Option<String>> {
    let Some((field, amount)) = fields
        .iter()
        .find(|(field, value)| field.local_field == "amount_cents" && !value.is_null())
    else {
        return Ok(None);
    };
    let mut expense = ExpenseFields::new(parse_amount(field, amount)?);
    expense.patch(fields.iter())?;
    directory::apply_links(tx, connection, &mut expense, fields.iter()).await?;
    let id = new_id();
    sqlx::query("INSERT INTO entities(id, kind) VALUES (?, 'expense')")
        .bind(&id)
        .execute(&mut **tx)
        .await?;
    persist_expense(tx, &id, &expense).await?;
    for field in mapping
        .fields
        .iter()
        .filter(|field| field.direction.imports())
    {
        sqlx::query(
            "INSERT INTO entity_field_owners(entity_id, field_key, connection_id) VALUES (?, ?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(&id)
        .bind(&field.local_field)
        .bind(connection)
        .execute(&mut **tx)
        .await?;
    }
    record_change(tx, &id).await?;
    Ok(Some(id))
}

async fn update_expense(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    id: &str,
    fields: &[&(&AnytypeFieldMapping, Value)],
    baseline: &Map<String, Value>,
) -> Result<()> {
    let previous: ExpenseFields = sqlx::query_as(
        "SELECT title, expense_date, amount_cents, note, billing_from, billing_to, origin_kind, category_id, store_id, counterparty_id
         FROM expenses WHERE id = ?",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let mut changed = previous.clone();
    changed.patch(
        fields
            .iter()
            .copied()
            .filter(|(field, value)| baseline.get(&field.external_field) != Some(value)),
    )?;
    directory::apply_links(tx, connection, &mut changed, fields.iter().copied()).await?;
    if changed != previous {
        persist_expense(tx, id, &changed).await?;
        record_change(tx, id).await?;
    }
    Ok(())
}

async fn persist_expense(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    expense: &ExpenseFields,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO expenses(id, origin_kind, title, expense_date, amount_cents, note, billing_from, billing_to,
             category_id, store_id, counterparty_id)
         VALUES (?, 'standalone', ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET title = excluded.title, expense_date = excluded.expense_date,
             amount_cents = excluded.amount_cents, note = excluded.note,
             billing_from = excluded.billing_from, billing_to = excluded.billing_to,
             category_id = excluded.category_id, store_id = excluded.store_id, counterparty_id = excluded.counterparty_id"
    ).bind(id).bind(&expense.title).bind(&expense.expense_date).bind(expense.amount_cents)
        .bind(&expense.note).bind(&expense.billing_from).bind(&expense.billing_to)
        .bind(&expense.category_id).bind(&expense.store_id).bind(&expense.counterparty_id)
        .execute(&mut **tx).await?;
    Ok(())
}

fn parse_amount(field: &AnytypeFieldMapping, value: &Value) -> Result<i64> {
    let invalid = Error::Invalid("Некорректная сумма в Anytype");
    if field.conversion.as_deref() == Some("rubles") {
        let text = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        let decimal = text.strip_prefix('-').unwrap_or(&text);
        return Ok(MoneyCents::rubles(decimal)?.get() * if decimal == text { 1 } else { -1 });
    }
    value.as_i64().ok_or(invalid)
}

fn parse_text(value: &Value) -> Result<Option<String>> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .map(|text| Some(text.to_owned()))
        .ok_or(Error::Invalid("Некорректное текстовое поле Anytype"))
}

fn parse_date(value: &Value) -> Result<Option<String>> {
    let Some(text) = parse_text(value)? else {
        return Ok(None);
    };
    let format = time::macros::format_description!("[year]-[month]-[day]");
    let date = text.split('T').next().unwrap_or(&text);
    time::Date::parse(date, format)
        .map(|date| Some(date.to_string()))
        .map_err(|_| Error::Invalid("Некорректная дата в Anytype"))
}

impl SqliteStore {
    pub(crate) async fn anytype_external_ids(
        &self,
        connection: &str,
        external_type: &str,
    ) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT external_id FROM entity_bindings WHERE connection_id = ? AND external_type = ? AND state = 'active'"
        ).bind(connection).bind(external_type).fetch_all(&self.pool).await?)
    }

    pub(crate) async fn apply_anytype_deletion(
        &self,
        connection: &str,
        external_type: &str,
        external_id: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let binding: Option<(String, String, bool)> = sqlx::query_as(
            "SELECT b.id, b.entity_id, COALESCE(ex.origin_kind = 'standalone', 0)
             FROM entity_bindings b LEFT JOIN expenses ex ON ex.id = b.entity_id
             WHERE b.connection_id = ? AND b.external_type = ? AND b.external_id = ? AND b.state = 'active'"
        ).bind(connection).bind(external_type).bind(external_id).fetch_optional(&mut *tx).await?;
        if let Some((binding, entity, standalone)) = binding {
            let state = if standalone { "archived" } else { "hidden" };
            sqlx::query("UPDATE entity_bindings SET state = ? WHERE id = ?")
                .bind(state)
                .bind(&binding)
                .execute(&mut *tx)
                .await?;
            let now = super::timestamp();
            if standalone {
                let changed = sqlx::query(
                    "UPDATE entities SET archived_at = ? WHERE id = ? AND archived_at IS NULL",
                )
                .bind(now)
                .bind(&entity)
                .execute(&mut *tx)
                .await?;
                if changed.rows_affected() != 0 {
                    sqlx::query(
                        "INSERT INTO change_log(operation, entity_id, binding_id, recorded_at, payload_json)
                         VALUES ('archive', ?, ?, ?, '{}')"
                    ).bind(entity).bind(binding).bind(now).execute(&mut *tx).await?;
                }
            } else {
                sqlx::query(
                    "INSERT INTO change_log(operation, binding_id, destination_connection_id, recorded_at, payload_json)
                     VALUES ('upsert', ?, ?, ?, '{}')"
                ).bind(binding).bind(connection).bind(now).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct OwnerCandidate {
    id: String,
    external_field: String,
    last_synced_fields_json: Option<sqlx::types::Json<Map<String, Value>>>,
}

impl SqliteStore {
    pub(crate) async fn assign_field_owner(
        &self,
        entity: &str,
        field: &str,
        connection: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let candidate: Option<OwnerCandidate> = sqlx::query_as(
            "SELECT b.id, fm.external_field, b.last_synced_fields_json
             FROM entity_bindings b JOIN entities e ON e.id = b.entity_id
             JOIN expenses ex ON ex.id = e.id JOIN connections c ON c.id = b.connection_id
             JOIN type_mappings tm ON tm.connection_id = c.id AND tm.local_type = 'expense' AND tm.external_type = b.external_type
             JOIN field_mappings fm ON fm.type_mapping_id = tm.id AND fm.local_field = ?
             WHERE b.entity_id = ? AND b.connection_id = ? AND b.state = 'active' AND e.archived_at IS NULL
               AND c.provider_key = 'anytype' AND c.read_enabled = 1 AND c.removed_at IS NULL
               AND fm.direction IN ('import', 'both')
               AND (ex.origin_kind = 'standalone' OR fm.local_field IN ('note', 'category_id'))
             LIMIT 1",
        ).bind(field).bind(entity).bind(connection).fetch_optional(&mut *tx).await?;
        let candidate = candidate.ok_or(Error::Invalid(
            "Подключение не может импортировать выбранное поле этой траты",
        ))?;
        sqlx::query(
            "INSERT INTO entity_field_owners(entity_id, field_key, connection_id) VALUES (?, ?, ?)
             ON CONFLICT(entity_id, field_key) DO UPDATE SET connection_id = excluded.connection_id",
        ).bind(entity).bind(field).bind(connection).execute(&mut *tx).await?;
        if let Some(mut baseline) = candidate.last_synced_fields_json {
            baseline.0.remove(&candidate.external_field);
            sqlx::query("UPDATE entity_bindings SET last_synced_fields_json = ? WHERE id = ?")
                .bind(Value::Object(baseline.0).to_string())
                .bind(candidate.id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn eligible_field_owners(
        &self,
        entity: &str,
        field: &str,
    ) -> Result<Vec<crate::application::ConnectionView>> {
        Ok(sqlx::query_as(
            "SELECT DISTINCT c.id AS connection_id, c.name, c.provider_key, c.selected, c.read_enabled, c.write_enabled
             FROM entity_bindings b JOIN entities e ON e.id = b.entity_id
             JOIN expenses ex ON ex.id = e.id JOIN connections c ON c.id = b.connection_id
             JOIN type_mappings tm ON tm.connection_id = c.id AND tm.local_type = 'expense' AND tm.external_type = b.external_type
             JOIN field_mappings fm ON fm.type_mapping_id = tm.id AND fm.local_field = ?
             WHERE b.entity_id = ? AND b.state = 'active' AND e.archived_at IS NULL
               AND c.provider_key = 'anytype' AND c.read_enabled = 1 AND c.removed_at IS NULL
               AND fm.direction IN ('import', 'both')
               AND (ex.origin_kind = 'standalone' OR fm.local_field IN ('note', 'category_id'))
             ORDER BY c.name, c.id",
        ).bind(field).bind(entity).fetch_all(&self.pool).await?)
    }
}
