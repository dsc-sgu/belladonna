use crate::drivers::{fns::Archive, json_file};
use crate::storage::sqlite::{SqliteStore, insert_receipt, new_id};
use crate::{Error, Result};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

pub struct Application {
    store: SqliteStore,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ConnectionView {
    pub connection_id: String,
    pub name: String,
    pub provider_key: String,
    pub selected: bool,
    pub read_enabled: bool,
    pub write_enabled: bool,
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    pub(crate) schema_version: u32,
    pub(crate) receipts: Vec<ReceiptView>,
    pub(crate) expenses: Vec<ExpenseView>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct ReceiptView {
    id: String,
    reported_total_cents: i64,
    item_total_cents: Option<i64>,
    total_reconciliation: String,
    occurred_at: String,
    fiscal_operation: Option<String>,
    fiscal_drive_number: Option<String>,
    fiscal_document_number: Option<String>,
    fiscal_sign: Option<String>,
    seller: Option<sqlx::types::Json<Value>>,
    store_id: Option<String>,
    store_name: Option<String>,
    store_address: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct ExpenseView {
    id: String,
    receipt_id: Option<String>,
    amount_cents: i64,
    title: String,
    expense_date: String,
    quantity_decimal: Option<String>,
    unit_price_cents: Option<i64>,
    store_id: Option<String>,
    category_id: Option<String>,
    note: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ExpenseSummary {
    pub id: String,
    pub receipt_id: Option<String>,
    pub expense_date: String,
    pub title: String,
    pub amount_cents: i64,
    pub category: Option<String>,
    pub note: Option<String>,
}

#[derive(Serialize)]
pub struct ExpenseReport {
    pub total_cents: i64,
    pub expenses: Vec<ExpenseSummary>,
}

impl Application {
    /// Opens the data directory and optionally initializes the database.
    ///
    /// # Errors
    /// Returns an error if the database cannot be opened or initialized.
    pub async fn open(directory: &Path, initialize: bool) -> Result<Self> {
        Ok(Self {
            store: SqliteStore::open(directory, initialize).await?,
        })
    }

    /// # Errors
    /// Returns an error if the migration history cannot be read.
    pub async fn schema_version(&self) -> Result<i64> {
        self.store.schema_version().await
    }

    /// # Errors
    /// Returns an error for an invalid account or a failed database write.
    pub async fn add_archive(&self, name: &str, account: &str) -> Result<String> {
        if account.trim().is_empty() {
            return Err(Error::Invalid("Укажите ID аккаунта ФНС"));
        }
        let id = new_id();
        let mut tx = self.store.pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM connections WHERE provider_key = 'fns' AND external_scope_id = ? AND removed_at IS NULL"
        ).bind(account).fetch_optional(&mut *tx).await?;
        if let Some(existing) = existing {
            tx.rollback().await?;
            return Err(Error::DuplicateAccount(existing));
        }
        sqlx::query("INSERT INTO connections(id, provider_key, name, external_scope_id, read_enabled, write_enabled)
            VALUES (?, 'fns', ?, ?, 1, 0)")
            .bind(&id).bind(name).bind(account).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// # Errors
    /// Returns an error if the output path cannot be resolved or saved.
    pub async fn add_json(&self, name: &str, path: &Path) -> Result<String> {
        let path = std::path::absolute(path)?;
        let path = path
            .to_str()
            .ok_or(Error::Invalid("Путь к файлу должен быть в UTF-8"))?;
        let id = new_id();
        sqlx::query("INSERT INTO connections(id, provider_key, name, external_scope_id, read_enabled, write_enabled, settings_json)
            VALUES (?, 'json', ?, ?, 0, 1, ?)")
            .bind(&id).bind(name).bind(path).bind(json!({"output": path}).to_string())
            .execute(&self.store.pool).await?;
        Ok(id)
    }

    /// # Errors
    /// Returns an error if the configured connections cannot be read.
    pub async fn list_connections(&self) -> Result<Vec<ConnectionView>> {
        self.store.connections().await
    }

    /// Replaces the selected connections in one transaction.
    ///
    /// # Errors
    /// Returns an error if an ID is unknown or the update fails.
    pub async fn set_selected_connections(&self, ids: &[String]) -> Result<()> {
        let mut tx = self.store.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE connections SET selected = 0 WHERE selected = 1")
            .execute(&mut *tx)
            .await?;
        for id in ids {
            let result = sqlx::query(
                "UPDATE connections SET selected = 1 WHERE id = ? AND removed_at IS NULL",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            if result.rows_affected() != 1 {
                tx.rollback().await?;
                return Err(Error::Invalid(
                    "Выбрано неизвестное или удалённое подключение",
                ));
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// # Errors
    /// Returns an error for an invalid archive or if its import fails.
    pub async fn import_archive(&self, connection: &str, path: &Path) -> Result<Value> {
        let text = tokio::fs::read_to_string(path).await?;
        let archive = Archive::parse(&text)?;
        let receipts = archive.receipts().collect::<Result<Vec<_>>>()?;
        let mut tx = self.store.pool.begin_with("BEGIN IMMEDIATE").await?;
        let scope: String = sqlx::query_scalar(
            "SELECT external_scope_id FROM connections
             WHERE id = ? AND provider_key = 'fns' AND removed_at IS NULL",
        )
        .bind(connection)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Invalid("Не найдено подключение для архива ФНС"))?;
        if archive.account_id.as_ref().is_some_and(|id| id != &scope) {
            tx.rollback().await?;
            return Err(Error::Invalid("Архив принадлежит другому аккаунту ФНС"));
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

    /// Returns active expenses for the inclusive date range.
    ///
    /// # Errors
    /// Returns an error if the range is reversed, the sum overflows or storage fails.
    pub async fn get_expense_report(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<ExpenseReport> {
        if let (Some(from), Some(to)) = (from, to)
            && from > to
        {
            return Err(Error::Invalid(
                "Начало периода должно предшествовать его концу",
            ));
        }
        let expenses = self.store.report_expenses(from, to).await?;
        let total_cents = expenses.iter().try_fold(0i64, |total, expense| {
            total
                .checked_add(expense.amount_cents)
                .ok_or(Error::Invalid("Переполнение суммы в копейках"))
        })?;
        Ok(ExpenseReport {
            total_cents,
            expenses,
        })
    }

    /// Publishes the local history to the selected JSON destinations.
    ///
    /// # Errors
    /// Returns an error if no destination is selected or publishing fails.
    pub async fn sync_run(&self) -> Result<Value> {
        let selected: Vec<_> = self
            .list_connections()
            .await?
            .into_iter()
            .filter(|connection| connection.selected)
            .collect();
        if selected.is_empty() {
            return Err(Error::Invalid("Выберите хотя бы одно подключение"));
        }
        let mut results = Vec::new();
        for connection in selected {
            if connection.provider_key != "json" {
                return Err(Error::Invalid(
                    "Для архивного подключения используйте import fns-archive",
                ));
            }
            let path: String =
                sqlx::query_scalar("SELECT external_scope_id FROM connections WHERE id = ?")
                    .bind(&connection.connection_id)
                    .fetch_one(&self.store.pool)
                    .await?;
            json_file::publish(path.into(), self.store.snapshot().await?).await?;
            results.push(json!({
                "connection_id": connection.connection_id,
                "read_status": null, "write_status": "succeeded"
            }));
        }
        Ok(
            json!({"run_id": new_id(), "state": "succeeded", "phase": "finished", "connections": results}),
        )
    }
}
