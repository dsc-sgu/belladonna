pub mod application;
mod domain;
mod drivers;
mod storage;

use serde_json::{Value, json};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Аккаунт ФНС уже подключён")]
    DuplicateAccount(String),
    #[error("Не удалось выполнить операцию с данными")]
    Database(#[from] sqlx::Error),
    #[error("Не удалось применить миграции")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("Не удалось прочитать или записать файл")]
    Io(#[from] std::io::Error),
    #[error("Некорректный JSON или неподдерживаемый формат записи")]
    Json(#[from] serde_json::Error),
    #[error("В этом каталоге уже идёт синхронизация")]
    SyncBusy(Option<String>),
    #[error("Назначение отклонило запись")]
    DeliveryRejected,
    #[error("Исход отправки требует сверки")]
    DeliveryUnknown,
    #[error("Фоновая операция прервана")]
    Task(#[from] tokio::task::JoinError),
}

impl Error {
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Invalid(_) | Self::Json(_) | Self::DuplicateAccount(_) => 2,
            Self::SyncBusy(_) => 4,
            _ => 1,
        }
    }

    #[must_use]
    pub fn response(&self) -> Value {
        let code = match self {
            Self::Invalid(_) => "invalid_input",
            Self::DuplicateAccount(_) => "account_already_connected",
            Self::Json(_) => "invalid_json",
            Self::Io(_) => "file_error",
            Self::Database(_) | Self::Migration(_) => "database_error",
            Self::Task(_) => "task_error",
            Self::SyncBusy(_) => "sync_busy",
            Self::DeliveryRejected => "delivery_rejected",
            Self::DeliveryUnknown => "delivery_unknown",
        };
        let details = match self {
            Self::DuplicateAccount(id) => json!({"connection_id": id}),
            Self::SyncBusy(Some(id)) => json!({"run_id": id}),
            _ => json!({}),
        };
        json!({"code": code, "message": self.to_string(), "details": details})
    }
}
