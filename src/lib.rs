pub mod application;
mod domain;
mod integrations;
mod platform;
mod storage;

use serde_json::{Value, json};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, serde::Serialize)]
pub struct FnsDetailDiagnostic {
    method: &'static str,
    endpoint: String,
    request: Value,
    status: u16,
    response: String,
    reason: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{provider} вернул HTTP {status}")]
    ProviderStatus { provider: &'static str, status: u16 },
    #[error("Не удалось получить ответ от {provider}")]
    Http {
        provider: &'static str,
        #[source]
        source: Box<reqwest::Error>,
    },
    #[error("Не удалось завершить вход в ФНС через Firefox")]
    Browser(#[source] Box<playwright_rs::Error>),
    #[error("Вход в ФНС подтвердил другой аккаунт")]
    AccountMismatch,
    #[error("Сессия ФНС истекла или отозвана")]
    FnsSessionExpired,
    #[error("Аккаунт ФНС уже подключён")]
    DuplicateAccount(String),
    #[error("Запись изменилась после открытия")]
    RevisionConflict {
        entity_id: String,
        expected_revision: i64,
        current_revision: i64,
    },
    #[error("Сумма превышает доступный остаток")]
    AllocationLimit {
        obligation: bool,
        entity_id: String,
        available_minor: i64,
        requested_minor: i64,
        currency_code: String,
    },
    #[error("Идентификатор команды уже использован для другого действия")]
    CommandIdConflict,
    #[error("Операция затрагивает закрытые периоды книги")]
    ClosedPeriods(Vec<String>),
    #[error("Не удалось выполнить операцию с данными")]
    Database(#[from] sqlx::Error),
    #[error("Не удалось применить миграции")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("Не удалось прочитать или записать файл")]
    Io(#[from] std::io::Error),
    #[error("Некорректный JSON или неподдерживаемый формат записи")]
    Json(#[from] serde_json::Error),
    #[error("Неподдерживаемый формат ответа ФНС ({record})")]
    FnsPayload {
        record: &'static str,
        #[source]
        source: Option<serde_json::Error>,
    },
    #[error("Не удалось разобрать детализацию чеков ФНС: {}", .0.len())]
    FnsDetailDiagnostics(Vec<FnsDetailDiagnostic>),
    #[error("ФНС вернул HTTP {}", .0.status)]
    FnsHttpStatus(Box<FnsDetailDiagnostic>),
    #[error("Этот процесс не управляет указанным запуском")]
    NotRunOwner,
    #[error("Синхронизация остановлена")]
    Cancelled,
    #[error("Фоновая синхронизация неожиданно завершилась")]
    RunAborted,
    #[error("Системное уведомление или настольное приложение недоступно")]
    DesktopUnavailable,
    #[error("Системное хранилище секрета недоступно")]
    SecretUnavailable,
    #[error("В этом каталоге уже идёт синхронизация")]
    SyncBusy(Option<String>),
    #[error("Назначение отклонило запись")]
    DeliveryRejected,
    #[error("Исход отправки требует сверки")]
    DeliveryUnknown,
    #[error("Не удалось разобрать операции OFX: {count}. Строка {line}: {reason}")]
    BankOfxRows {
        count: usize,
        line: usize,
        reason: String,
    },
    #[error("Часть строк CSV не удалось однозначно связать с выпиской OFX")]
    BankCsvUnmatched {
        ambiguous_rows: usize,
        unmatched_rows: usize,
    },
    #[error("Есть конфликт описания или изменения защищённых полей книги в Anytype")]
    AnytypeLedgerImportIssues {
        transaction_ids: Vec<String>,
        ignored_fields: Vec<String>,
    },
    #[error("Не хватает сопоставлений для публикации книги в Anytype")]
    IncompleteLedgerMapping(Vec<String>),
    #[error("Фоновая операция прервана")]
    Task(#[from] tokio::task::JoinError),
}

impl Error {
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Invalid(_)
            | Self::BankOfxRows { .. }
            | Self::Json(_)
            | Self::FnsPayload { .. }
            | Self::DuplicateAccount(_)
            | Self::RevisionConflict { .. }
            | Self::AllocationLimit { .. }
            | Self::CommandIdConflict
            | Self::ClosedPeriods(_) => 2,
            Self::SyncBusy(_) => 4,
            _ => 1,
        }
    }

    #[must_use]
    pub fn response(&self) -> Value {
        let code = match self {
            Self::Invalid(_) | Self::BankOfxRows { .. } => "invalid_input",
            Self::RevisionConflict { .. } => "revision_conflict",
            Self::AllocationLimit {
                obligation: true, ..
            } => "allocation_exceeds_obligation",
            Self::AllocationLimit {
                obligation: false, ..
            } => "allocation_exceeds_payment",
            Self::CommandIdConflict => "command_id_conflict",
            Self::ClosedPeriods(_) => "closed_accounting_periods",
            Self::ProviderStatus { .. } | Self::Http { .. } | Self::FnsHttpStatus(_) => {
                "provider_error"
            }
            Self::Browser(_) => "browser_authentication_error",
            Self::AccountMismatch => "account_mismatch",
            Self::FnsSessionExpired => "fns_session_expired",
            Self::DuplicateAccount(_) => "account_already_connected",
            Self::Json(_) | Self::FnsPayload { .. } | Self::FnsDetailDiagnostics(_) => {
                "invalid_json"
            }
            Self::Io(_) => "file_error",
            Self::Database(_) | Self::Migration(_) => "database_error",
            Self::Task(_) => "task_error",
            Self::SyncBusy(_) => "sync_busy",
            Self::DesktopUnavailable => "desktop_unavailable",
            Self::SecretUnavailable => "secret_unavailable",
            Self::NotRunOwner => "not_run_owner",
            Self::Cancelled => "cancelled",
            Self::RunAborted => "run_aborted",
            Self::DeliveryRejected => "delivery_rejected",
            Self::DeliveryUnknown => "delivery_unknown",
            Self::BankCsvUnmatched { .. } => "bank_csv_unmatched",
            Self::IncompleteLedgerMapping(_) => "incomplete_ledger_mapping",
            Self::AnytypeLedgerImportIssues { .. } => "anytype_ledger_import_issues",
        };
        let details = match self {
            Self::BankOfxRows {
                count,
                line,
                reason,
            } => json!({"unparsed_rows":count,"line":line,"reason":reason}),
            Self::DuplicateAccount(id) => json!({"connection_id": id}),
            Self::RevisionConflict {
                entity_id,
                expected_revision,
                current_revision,
            } => json!({
                "entity_id": entity_id, "expected_revision": expected_revision, "current_revision": current_revision
            }),
            Self::AllocationLimit {
                obligation,
                entity_id,
                available_minor,
                requested_minor,
                currency_code,
            } => {
                let key = if *obligation {
                    "obligation_id"
                } else {
                    "payment_id"
                };
                json!({ (key): entity_id, "available_minor": available_minor,
                    "requested_minor": requested_minor, "currency_code": currency_code })
            }
            Self::AnytypeLedgerImportIssues {
                transaction_ids,
                ignored_fields,
            } => json!({"transaction_ids": transaction_ids, "ignored_fields": ignored_fields}),
            Self::BankCsvUnmatched {
                ambiguous_rows,
                unmatched_rows,
            } => json!({"ambiguous_rows": ambiguous_rows, "unmatched_rows": unmatched_rows}),
            Self::ClosedPeriods(ids) => json!({"period_ids": ids}),
            Self::IncompleteLedgerMapping(fields) => json!({"missing_mappings": fields}),
            Self::SyncBusy(Some(id)) => json!({"run_id": id}),
            Self::FnsDetailDiagnostics(reports) => json!({"fns_details": reports}),
            Self::FnsHttpStatus(report) => json!({"fns_details": [report]}),
            _ => json!({}),
        };
        json!({"code": code, "message": self.to_string(), "details": details})
    }
}
