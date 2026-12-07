#[cfg(target_os = "linux")]
pub use crate::platform::desktop::run_notification_action;
pub use crate::platform::desktop::{DesktopNotifier, open_window};
#[cfg(target_os = "windows")]
pub use crate::platform::desktop_windows::activate as activate_notification;
mod bank;
mod ledger_descriptions;
pub use ledger_descriptions::TransactionDescriptionConflict;
mod manual_transactions;
pub use manual_transactions::{
    ManualTransactionChange, ManualTransactionChangeDraft, ManualTransactionChangePreview,
    ManualTransactionVersion,
};
mod manual_payments;
pub use manual_payments::{ManualPaymentPostingDraft, PaymentFunding};
mod own_transfers;
pub use own_transfers::{OwnTransferDraft, OwnTransferView};
mod bank_refunds;
pub use bank_refunds::{BankRefundDraft, BankRefundPreview};
mod bank_manual_matches;
pub use bank_manual_matches::{
    BankManualDecision, BankManualMatch, BankPaymentReviewDecision, BankPaymentReviewDraft,
};
mod bank_allocations;
pub use bank_allocations::{
    BankAllocationDraft, BankAllocationOutcome, BankAllocationPart, BankAllocationVersion,
};
mod bank_cards;
pub use bank::{
    AccountHistoryExtension, AccountHistoryPreview, BankEntrySourceView, BankEntryView,
    BankPostingSource, ExtendAccountHistoryDraft,
};
pub use bank_cards::{BankCardDraft, BankCardOrigin, BankCardStatus, BankCardView};
mod evidence;
pub use evidence::{
    DocumentSourceView, ReceiptDocumentView, ReceiptItemView, ReceiptSettlementView,
};
mod purchase_identity;
mod purchases;
pub use purchase_identity::{
    PurchaseAttributionPart, PurchaseIdentityCandidate, PurchaseIdentityDraft,
};
pub use purchases::{PurchaseDraft, PurchaseEvidence, PurchaseEvidenceDraft, PurchaseView};
mod advances;
mod settlement;
mod settlement_recognition;
pub use advances::{
    AdvanceApplicationDraft, AdvanceOutcome, AdvanceRefundDraft, AdvanceReserveDraft,
    AdvanceReserveRecognition, AdvanceView,
};
pub use settlement::{
    CounterpartyView, ObligationDirection, ObligationDraft, ObligationView, PaymentDirection,
    PaymentDraft, PaymentView, RepaymentPart, SettlementDraft, SettlementOutcome,
    SettlementPreview,
};
pub use settlement_recognition::{
    ConfirmedSettlementPart, ConfirmedSettlementRecognitionDraft, RecognitionPreview,
    SettlementBookOutcome, SettlementBookPreview, SettlementRecognitionDraft,
    SettlementRecognitionPart,
};
mod ledger;
pub(crate) use ledger::BookFlowLine;
pub use ledger::{
    AccountDraft, AccountType, AccountView, BookExpenseLine, BookExpenseReport, BookView,
    JournalEntry, ManualTransactionDraft, PostingDraft, PostingSide, PostingView,
    SavingsRateComparison, SavingsRateExpense, SavingsRatePeriod,
};
mod reminders;
pub use reminders::{NotificationSink, ReminderSchedule, SchedulePreview, system_timezone};
mod anytype_sync;
pub(crate) mod connections;
mod expenses;
pub use crate::drivers::fns::http::FnsHttpReader;
pub use crate::platform::firefox::FirefoxAuthenticator;
pub use connections::{
    AnytypeCredential, AnytypeDraft, AnytypeField, AnytypeFieldMapping, AnytypeMapping,
    AnytypeSpace, AnytypeType, ConnectionSettings, FieldDirection, ProviderDescription,
    SavedConnection, SecretStore,
};
pub(crate) mod fns;
pub use fns::{
    FnsAuthenticator, FnsAuxiliary, FnsPage, FnsReader, FnsRecord, FnsSession, FnsSourceRecord,
};

pub(crate) mod delivery;

pub use delivery::{Reconciliation, WriteAttempt, WriteContext, WriteDriver};
pub(crate) mod sync;

pub use sync::{ConnectionResult, RunStatus};

use crate::drivers::fns::Archive;
use crate::storage::sqlite::{SqliteStore, new_id};
use crate::{Error, Result};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Application {
    store: SqliteStore,
    directory: PathBuf,
    json_writer: Arc<dyn WriteDriver>,
    fns: Option<fns::FnsPorts>,
    secrets: Arc<dyn SecretStore>,
    active: Arc<Mutex<Option<sync::ActiveRun>>>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ConnectionView {
    pub connection_id: String,
    pub name: String,
    pub provider_key: String,
    pub selected: bool,
    pub read_enabled: bool,
    pub write_enabled: bool,
    pub delivery_issue: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    pub(crate) schema_version: u32,
    pub(crate) receipts: Vec<ReceiptView>,
    pub(crate) expenses: Vec<ExpenseView>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ReceiptView {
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
    billing_from: Option<String>,
    billing_to: Option<String>,
    counterparty_id: Option<String>,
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
    pub unallocated_receipts: Vec<UnallocatedReceipt>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct UnallocatedReceipt {
    pub id: String,
    pub occurred_at: String,
    pub reported_total_cents: i64,
    pub store_name: Option<String>,
}

impl Application {
    /// Opens the data directory and optionally initializes the database.
    ///
    /// # Errors
    /// Returns an error if the database cannot be opened or initialized.
    pub async fn open(directory: &Path, initialize: bool) -> Result<Self> {
        Self::with_store(directory, SqliteStore::open(directory, initialize).await?)
    }

    /// Opens an existing database without applying migrations or allowing writes.
    ///
    /// # Errors
    /// Returns an error if the database cannot be opened.
    pub async fn open_read_only(directory: &Path) -> Result<Self> {
        Self::with_store(directory, SqliteStore::open_read_only(directory).await?)
    }

    fn with_store(directory: &Path, store: SqliteStore) -> Result<Self> {
        Ok(Self {
            store,
            directory: std::path::absolute(directory)?,
            json_writer: Arc::new(crate::drivers::json_file::JsonFile),
            active: Arc::new(Mutex::new(None)),
            secrets: Arc::new(crate::platform::secrets::SystemSecrets),
            fns: Some(fns::FnsPorts {
                auth: Arc::new(FirefoxAuthenticator::default()),
                reader: Arc::new(FnsHttpReader::new("https://mco.nalog.ru")?),
            }),
        })
    }

    #[must_use]
    pub fn with_json_writer(mut self, writer: Arc<dyn WriteDriver>) -> Self {
        self.json_writer = writer;
        self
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
        let restored: Option<String> = sqlx::query_scalar(
            "UPDATE connections SET removed_at = NULL, selected = 0, name = ?, settings_json = '{}',
                 config_revision = config_revision + 1
             WHERE id = (SELECT id FROM connections WHERE provider_key = 'fns' AND external_scope_id = ?
                          AND removed_at IS NOT NULL ORDER BY removed_at DESC LIMIT 1)
             RETURNING id"
        ).bind(name).bind(account).fetch_optional(&mut *tx).await?;
        if let Some(id) = restored {
            tx.commit().await?;
            return Ok(id);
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
        let path = self.json_output_path(path).await?;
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

    async fn json_output_path(&self, path: &Path) -> Result<PathBuf> {
        let output = std::path::absolute(path)?;
        let name = output
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .ok_or(Error::Invalid("Укажите файл выгрузки JSON"))?;
        let reserved = [
            "belladonna.sqlite",
            "belladonna.sqlite-wal",
            "belladonna.sqlite-shm",
            "belladona.sqlite",
            "belladona.sqlite-wal",
            "belladona.sqlite-shm",
            "sync.lock",
            "window.lock",
            "window.activate",
        ];
        if reserved
            .iter()
            .any(|entry| name.eq_ignore_ascii_case(entry))
            && let Some(parent) = output.parent()
            && let Ok(parent) = tokio::fs::canonicalize(parent).await
            && parent == tokio::fs::canonicalize(&self.directory).await?
        {
            return Err(Error::Invalid(
                "Этот файл используется хранилищем Белладонны",
            ));
        }
        Ok(output)
    }

    /// Updates the name of an active connection and returns the new revision.
    ///
    /// # Errors
    /// Returns an error if the name is empty, the revision is stale or storage fails.
    pub async fn rename_connection(
        &self,
        id: &str,
        name: &str,
        expected_revision: i64,
    ) -> Result<i64> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("Укажите название подключения"));
        }
        let revision: Option<i64> = sqlx::query_scalar(
            "UPDATE connections SET name = ?, config_revision = config_revision + 1
             WHERE id = ? AND removed_at IS NULL AND config_revision = ? RETURNING config_revision",
        )
        .bind(name)
        .bind(id)
        .bind(expected_revision)
        .fetch_optional(&self.store.pool)
        .await?;
        revision.ok_or(Error::Invalid("Настройки подключения уже изменились"))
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
        self.store
            .apply_fns_archive(connection, &archive, &[])
            .await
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
        let format = time::macros::format_description!("[year]-[month]-[day]");
        for date in [from, to].into_iter().flatten() {
            time::Date::parse(date, format)
                .map_err(|_| Error::Invalid("Укажите дату в формате ГГГГ-ММ-ДД"))?;
        }
        let (expenses, unallocated_receipts) = self.store.report_expenses(from, to).await?;
        let total_cents = expenses.iter().try_fold(0i64, |total, expense| {
            total
                .checked_add(expense.amount_cents)
                .ok_or(Error::Invalid("Переполнение суммы в копейках"))
        })?;
        Ok(ExpenseReport {
            total_cents,
            expenses,
            unallocated_receipts,
        })
    }
}

#[must_use]
pub fn default_data_directory() -> Option<PathBuf> {
    for name in ["XDG_DATA_HOME", "LOCALAPPDATA"] {
        if let Some(path) = std::env::var_os(name).filter(|path| !path.is_empty()) {
            return Some(PathBuf::from(path).join("belladonna"));
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let directory = if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/share"
    };
    Some(home.join(directory).join("belladonna"))
}
