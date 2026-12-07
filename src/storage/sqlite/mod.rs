mod account_history;
mod advances;
mod anytype;
mod anytype_import;
mod bank;
mod bank_allocations;
mod bank_cards;
mod bank_csv;
mod bank_manual_matches;
mod bank_refunds;
mod command_outcomes;
mod connections;
mod delivery;
mod evidence;
mod expenses;
mod fns;
mod ledger;
mod ledger_descriptions;
mod manual_payments;
mod manual_transactions;
mod merge;
mod own_transfers;
mod purchase_identity;
mod purchases;
mod reminders;
mod settlement;
mod settlement_recognition;
mod sync;

use crate::application::{
    ConnectionView, ExpenseSummary, ExpenseView, ReceiptView, Snapshot, UnallocatedReceipt,
};
use crate::domain::{FiscalIdentity, FiscalOperation, MoneyCents, StoreLocation};
use crate::drivers::fns::IncomingReceipt;
use crate::{Error, Result};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub(crate) struct SqliteStore {
    pub(crate) pool: SqlitePool,
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(crate) fn timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

const RECEIPT_VIEW: &str = "SELECT r.id, r.reported_total_cents, r.item_total_cents,
             CASE WHEN r.item_total_cents IS NULL THEN 'insufficient_data'
                  WHEN r.item_total_cents = r.reported_total_cents THEN 'match'
                  ELSE 'mismatch' END AS total_reconciliation,
             r.occurred_at, r.fiscal_operation, f.drive_number AS fiscal_drive_number,
             f.document_number AS fiscal_document_number, f.fiscal_sign,
             r.seller_json AS seller, r.store_id, s.name AS store_name, s.address AS store_address
             FROM receipts r JOIN entities e USING(id)
             LEFT JOIN receipt_fiscal_ids f ON f.receipt_id = r.id
             LEFT JOIN stores s ON s.id = r.store_id
             WHERE e.archived_at IS NULL AND (?1 IS NULL OR r.id = ?1) ORDER BY r.occurred_at, r.id";

async fn database_path(directory: &Path) -> Result<PathBuf> {
    let current = directory.join("belladonna.sqlite");
    let legacy = directory.join("belladona.sqlite");
    if !tokio::fs::try_exists(&current).await? && tokio::fs::try_exists(&legacy).await? {
        return Ok(legacy);
    }
    Ok(current)
}

impl SqliteStore {
    pub(crate) async fn open(directory: &Path, initialize: bool) -> Result<Self> {
        if initialize {
            tokio::fs::create_dir_all(directory).await?;
        }
        let filename = database_path(directory).await?;
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(8))
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(filename)
                    .create_if_missing(initialize)
                    .foreign_keys(true)
                    .journal_mode(SqliteJournalMode::Wal)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await?;
        sqlx::migrate!().run(&pool).await?;
        Ok(Self { pool })
    }

    pub(crate) async fn open_read_only(directory: &Path) -> Result<Self> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(database_path(directory).await?)
                    .read_only(true)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await?;
        Ok(Self { pool })
    }

    pub(crate) async fn schema_version(&self) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations WHERE success")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    pub(crate) async fn connections(&self) -> Result<Vec<ConnectionView>> {
        Ok(sqlx::query_as(
            "SELECT c.id AS connection_id, c.name, c.provider_key, c.selected, c.read_enabled, c.write_enabled,
                    (SELECT d.state FROM delivery_plans p JOIN delivery_operations d ON d.plan_id = p.id
                        WHERE c.provider_key = 'anytype' AND p.connection_id = c.id AND p.state = 'pending'
                          AND d.state IN ('unknown', 'failed')
                        ORDER BY d.ordinal LIMIT 1
                    ) AS delivery_issue
             FROM connections c WHERE c.removed_at IS NULL ORDER BY c.name, c.id",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn report_expenses(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<(Vec<ExpenseSummary>, Vec<UnallocatedReceipt>)> {
        let mut tx = self.pool.begin().await?;
        let expenses = sqlx::query_as(
            "WITH confirmed AS (
                SELECT m.manual_expense_id, m.receipt_item_id FROM expense_matches m
                JOIN entities manual ON manual.id = m.manual_expense_id
                JOIN entities position ON position.id = m.receipt_item_id
                WHERE m.confirmed_at IS NOT NULL AND manual.archived_at IS NULL AND position.archived_at IS NULL
             )
             SELECT ex.id, ex.receipt_id, ex.expense_date, ex.title, ex.amount_cents,
                    c.name AS category, COALESCE(ex.note, manual.note) AS note
             FROM expenses ex JOIN entities e USING(id)
             LEFT JOIN confirmed matched ON matched.receipt_item_id = ex.id
             LEFT JOIN expenses manual ON manual.id = matched.manual_expense_id
             LEFT JOIN expense_categories c ON c.id = COALESCE(ex.category_id, manual.category_id)
             WHERE e.archived_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM confirmed WHERE manual_expense_id = ex.id)
               AND (?1 IS NULL OR ex.expense_date >= ?1) AND (?2 IS NULL OR ex.expense_date <= ?2)
             ORDER BY ex.expense_date DESC, ex.id"
        ).bind(from).bind(to).fetch_all(&mut *tx).await?;
        let missing = sqlx::query_as(
            "SELECT r.id, r.occurred_at, r.reported_total_cents, s.name AS store_name
             FROM receipts r JOIN entities e USING(id) LEFT JOIN stores s ON s.id = r.store_id
             WHERE e.archived_at IS NULL AND r.item_total_cents IS NULL
               AND (?1 IS NULL OR substr(r.occurred_at, 1, 10) >= ?1)
               AND (?2 IS NULL OR substr(r.occurred_at, 1, 10) <= ?2)
             ORDER BY r.occurred_at DESC, r.id",
        )
        .bind(from)
        .bind(to)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((expenses, missing))
    }

    pub(crate) async fn receipt(&self, id: &str) -> Result<ReceiptView> {
        sqlx::query_as(RECEIPT_VIEW)
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(Error::Invalid("Чек не найден"))
    }

    async fn snapshot(tx: &mut Transaction<'_, Sqlite>) -> Result<Snapshot> {
        let receipts: Vec<ReceiptView> = sqlx::query_as(RECEIPT_VIEW)
            .bind(Option::<&str>::None)
            .fetch_all(&mut **tx)
            .await?;
        let expenses: Vec<ExpenseView> = sqlx::query_as(
            "SELECT ex.id, ex.receipt_id, ex.amount_cents, ex.title, ex.expense_date, ex.quantity_decimal,
                    ex.unit_price_cents, COALESCE(r.store_id, ex.store_id) AS store_id, ex.category_id, ex.note,
                    ex.billing_from, ex.billing_to, ex.counterparty_id
             FROM expenses ex JOIN entities e USING(id) LEFT JOIN receipts r ON r.id = ex.receipt_id
             WHERE e.archived_at IS NULL
             ORDER BY ex.expense_date, ex.receipt_id, ex.receipt_position, ex.id",
        )
        .fetch_all(&mut **tx)
        .await?;
        Ok(Snapshot {
            schema_version: 1,
            receipts,
            expenses,
        })
    }
}

pub(crate) async fn insert_receipt(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    incoming: &IncomingReceipt<'_>,
) -> Result<bool> {
    let receipt = &incoming.receipt;
    let previous: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT b.entity_id, r.fiscal_json,
                (SELECT payload_json FROM source_records s
                 WHERE s.connection_id = b.connection_id AND s.record_kind = 'receipt_header'
                   AND s.record_key = b.external_id ORDER BY s.observed_at DESC, s.id DESC LIMIT 1)
         FROM entity_bindings b JOIN receipts r ON r.id = b.entity_id
         WHERE b.connection_id = ? AND b.external_type = 'receipt' AND b.external_id = ?",
    )
    .bind(connection)
    .bind(&receipt.key)
    .fetch_optional(&mut **tx)
    .await?;
    let raw_detail = incoming.detail.map(RawValue::get);
    if let Some((_, stored_detail, header)) = &previous
        && header.as_deref() == Some(incoming.header.get())
        && (raw_detail.is_none() || stored_detail.as_deref() == raw_detail)
    {
        return Ok(false);
    }
    let fiscal_match = find_fiscal_receipt(tx, receipt.identity.as_ref()).await?;
    let id = fiscal_match
        .clone()
        .or_else(|| previous.as_ref().map(|(id, _, _)| id.clone()))
        .unwrap_or_else(new_id);
    if previous.is_none() && fiscal_match.is_none() {
        sqlx::query("INSERT INTO entities(id, kind) VALUES (?, 'receipt')")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
    }
    if let Some((duplicate, _, _)) = &previous
        && duplicate != &id
    {
        merge::receipts(tx, &id, duplicate).await?;
    }
    let stored_detail: Option<String> =
        sqlx::query_scalar("SELECT fiscal_json FROM receipts WHERE id = ?")
            .bind(&id)
            .fetch_optional(&mut **tx)
            .await?
            .flatten();
    let update_detail = raw_detail.is_some() && stored_detail.as_deref() != raw_detail;
    if stored_detail.is_none() || update_detail {
        save_receipt(tx, &id, incoming).await?;
        save_positions(tx, &id, incoming).await?;
    }
    if let Some(identity) = &receipt.identity {
        save_fiscal_identity(tx, &id, identity).await?;
    }
    if previous.is_none() {
        sqlx::query(
            "INSERT INTO entity_bindings(id, connection_id, external_type, external_id, entity_id)
             VALUES (?, ?, 'receipt', ?, ?)",
        )
        .bind(new_id())
        .bind(connection)
        .bind(&receipt.key)
        .bind(&id)
        .execute(&mut **tx)
        .await?;
    }
    record_source(
        tx,
        connection,
        &id,
        "receipt_header",
        &receipt.key,
        incoming.header,
    )
    .await?;
    if let Some(detail) = incoming.detail {
        record_source(tx, connection, &id, "receipt_detail", &receipt.key, detail).await?;
    }
    record_change(tx, &id).await?;
    Ok(true)
}

async fn find_fiscal_receipt(
    tx: &mut Transaction<'_, Sqlite>,
    identity: Option<&FiscalIdentity>,
) -> Result<Option<String>> {
    let Some(identity) = identity else {
        return Ok(None);
    };
    Ok(sqlx::query_scalar(
        "SELECT receipt_id FROM receipt_fiscal_ids
         WHERE drive_number = ? AND document_number = ? AND fiscal_sign = ?",
    )
    .bind(&identity.drive)
    .bind(&identity.document)
    .bind(&identity.sign)
    .fetch_optional(&mut **tx)
    .await?)
}

async fn save_fiscal_identity(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    identity: &FiscalIdentity,
) -> Result<()> {
    let result = sqlx::query(
        "INSERT INTO receipt_fiscal_ids(receipt_id, drive_number, document_number, fiscal_sign)
         VALUES (?, ?, ?, ?) ON CONFLICT(receipt_id) DO UPDATE SET receipt_id = excluded.receipt_id
         WHERE drive_number = excluded.drive_number AND document_number = excluded.document_number
           AND fiscal_sign = excluded.fiscal_sign",
    )
    .bind(id)
    .bind(&identity.drive)
    .bind(&identity.document)
    .bind(&identity.sign)
    .execute(&mut **tx)
    .await?;
    if result.rows_affected() != 1 {
        return Err(Error::Invalid(
            "Фискальные реквизиты противоречат сохранённому чеку",
        ));
    }
    Ok(())
}

async fn save_receipt(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    incoming: &IncomingReceipt<'_>,
) -> Result<()> {
    let receipt = &incoming.receipt;
    let store = match &receipt.store {
        Some(location) => Some(find_or_insert_store(tx, location).await?),
        None => None,
    };
    let format = time::macros::format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]"
    );
    let occurred_at = receipt
        .occurred_at
        .format(format)
        .map_err(|_| Error::Invalid("Некорректная дата расчёта ФНС"))?;
    sqlx::query(
        "INSERT INTO receipts(id, occurred_at, fiscal_operation, reported_total_cents,
             item_total_cents, detail_state, fiscal_json, seller_json, store_id, currency_code, electronic_amount_minor)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'RUB', ?)
         ON CONFLICT(id) DO UPDATE SET occurred_at = excluded.occurred_at,
             fiscal_operation = COALESCE(excluded.fiscal_operation, receipts.fiscal_operation),
             reported_total_cents = excluded.reported_total_cents,
             item_total_cents = COALESCE(excluded.item_total_cents, receipts.item_total_cents),
             detail_state = excluded.detail_state, fiscal_json = excluded.fiscal_json,
             currency_code = excluded.currency_code, electronic_amount_minor = excluded.electronic_amount_minor,
             seller_json = excluded.seller_json, store_id = COALESCE(excluded.store_id, receipts.store_id)"
    ).bind(id).bind(occurred_at).bind(receipt.operation.map(FiscalOperation::as_str))
        .bind(receipt.reported_total.get()).bind(receipt.item_total()?.map(MoneyCents::get))
        .bind(if incoming.detail.is_some() { "available" } else { "missing" })
        .bind(incoming.detail.map(RawValue::get)).bind(serde_json::to_string(&receipt.seller)?)
        .bind(store).bind(incoming.electronic_amount.map(MoneyCents::get)).execute(&mut **tx).await?;
    Ok(())
}

async fn find_or_insert_store(
    tx: &mut Transaction<'_, Sqlite>,
    location: &StoreLocation,
) -> Result<String> {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM stores WHERE name = ? AND address = ? ORDER BY id LIMIT 1",
    )
    .bind(&location.name)
    .bind(&location.address)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = new_id();
    sqlx::query("INSERT INTO entities(id, kind) VALUES (?, 'store')")
        .bind(&id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO stores(id, name, address) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(&location.name)
        .bind(&location.address)
        .execute(&mut **tx)
        .await?;
    record_change(tx, &id).await?;
    Ok(id)
}

#[derive(sqlx::FromRow)]
struct StoredPosition {
    id: String,
    title: String,
    amount_cents: i64,
    quantity_decimal: Option<String>,
    unit_price_cents: Option<i64>,
}

async fn save_positions(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    incoming: &IncomingReceipt<'_>,
) -> Result<()> {
    let receipt = &incoming.receipt;
    let Some(items) = &receipt.detail else {
        return Ok(());
    };
    let mut previous: Vec<StoredPosition> = sqlx::query_as(
        "SELECT ex.id, ex.title, ex.amount_cents, ex.quantity_decimal, ex.unit_price_cents
         FROM expenses ex JOIN entities e ON e.id = ex.id
         WHERE ex.receipt_id = ? AND e.archived_at IS NULL ORDER BY ex.receipt_position, ex.id",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let date = receipt.occurred_at.date().to_string();
    let mut matched = Vec::with_capacity(items.len());
    for item in items {
        let exact = previous.iter().position(|old| {
            old.title == item.title
                && old.amount_cents.unsigned_abs() == item.amount.get().unsigned_abs()
                && old.quantity_decimal == item.quantity
                && old.unit_price_cents == item.price.map(MoneyCents::get)
        });
        matched.push(exact.map(|index| previous.remove(index).id));
    }
    for (index, (item, existing)) in items.iter().zip(matched).enumerate() {
        let position =
            i64::try_from(index + 1).map_err(|_| Error::Invalid("Слишком много позиций"))?;
        let amount = receipt.operation.map_or(item.amount, |operation| {
            operation.expense_amount(item.amount)
        });
        let expense_id = if let Some(id) = existing {
            id
        } else {
            let id = new_id();
            sqlx::query("INSERT INTO entities(id, kind) VALUES (?, 'expense')")
                .bind(&id)
                .execute(&mut **tx)
                .await?;
            id
        };
        sqlx::query(
            "INSERT INTO expenses(id, origin_kind, title, expense_date, amount_cents, receipt_id,
                 receipt_position, quantity_decimal, unit_price_cents, currency_code)
             VALUES (?, 'receipt_item', ?, ?, ?, ?, ?, ?, ?, 'RUB')
             ON CONFLICT(id) DO UPDATE SET title = excluded.title, expense_date = excluded.expense_date,
                  amount_cents = excluded.amount_cents, receipt_position = excluded.receipt_position,
                  quantity_decimal = excluded.quantity_decimal, unit_price_cents = excluded.unit_price_cents,
                  currency_code = excluded.currency_code"
        ).bind(&expense_id).bind(&item.title).bind(&date).bind(amount.get()).bind(id).bind(position)
            .bind(&item.quantity).bind(item.price.map(MoneyCents::get)).execute(&mut **tx).await?;
        record_change(tx, &expense_id).await?;
    }
    for StoredPosition { id, .. } in previous {
        sqlx::query("UPDATE entities SET archived_at = ? WHERE id = ?")
            .bind(timestamp())
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("INSERT INTO change_log(operation, entity_id, recorded_at, payload_json) VALUES ('archive', ?, ?, '{}')")
            .bind(&id).bind(timestamp()).execute(&mut **tx).await?;
    }
    Ok(())
}

async fn record_source(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    entity: &str,
    kind: &str,
    key: &str,
    raw: &RawValue,
) -> Result<()> {
    let record = upsert_source(tx, connection, kind, key, raw).await?;
    sqlx::query(
        "INSERT INTO source_entity_links(source_record_id, entity_id) VALUES (?, ?)
         ON CONFLICT(source_record_id, entity_id) DO NOTHING",
    )
    .bind(record)
    .bind(entity)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_source(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    kind: &str,
    key: &str,
    raw: &RawValue,
) -> Result<i64> {
    let hash = format!("{:x}", Sha256::digest(raw.get().as_bytes()));
    Ok(sqlx::query_scalar(
        "INSERT INTO source_records(connection_id, record_kind, record_key, content_hash, observed_at, payload_json)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(connection_id, record_kind, record_key, content_hash)
         DO UPDATE SET observed_at = excluded.observed_at RETURNING id"
    ).bind(connection).bind(kind).bind(key).bind(hash).bind(timestamp()).bind(raw.get())
        .fetch_one(&mut **tx).await?)
}

async fn record_change(tx: &mut Transaction<'_, Sqlite>, entity: &str) -> Result<()> {
    sqlx::query("INSERT INTO change_log(operation, entity_id, recorded_at, payload_json) VALUES ('upsert', ?, ?, '{}')")
        .bind(entity).bind(timestamp()).execute(&mut **tx).await?;
    Ok(())
}
