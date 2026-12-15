//! «Мои чеки онлайн»: чтение HTTP API и фискальных документов без зависимости от хранилища.
//! Для HTTP клиенту нужна уже подтверждённая [`Session`].

mod export;
#[cfg(feature = "firefox")]
pub mod firefox;
mod header;
mod http;
mod receipt;
mod session;

pub use export::Download;
pub use header::receipt_key;
pub use http::Client;
pub use receipt::{Code, Correction, Item, ProductCode, Provider, Receipt, parse};
use serde_json::{Value, value::RawValue};
pub use session::{Session, account_id};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, serde::Serialize)]
pub struct Diagnostic {
    pub method: &'static str,
    pub endpoint: String,
    pub request: Value,
    pub status: u16,
    pub response: String,
    pub reason: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[cfg(feature = "firefox")]
    #[error("Не удалось завершить вход в ФНС через Firefox")]
    Browser(#[source] Box<playwright_rs::Error>),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Не удалось получить ответ от ФНС")]
    Http(#[source] Box<reqwest::Error>),
    #[error("Вход в ФНС подтвердил другой аккаунт")]
    AccountMismatch,
    #[error("Сессия ФНС истекла или отозвана")]
    SessionExpired,
    #[error("Некорректный JSON")]
    Json(#[from] serde_json::Error),
    #[error("Неподдерживаемый формат ответа ФНС ({record})")]
    Payload {
        record: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("Не удалось разобрать детализацию чека ФНС")]
    Detail(Box<Diagnostic>),
    #[error("ФНС вернул HTTP {}", .0.status)]
    HttpStatus(Box<Diagnostic>),
    #[error("Запрос отменён")]
    Cancelled,
}

pub struct Page {
    pub receipts: Vec<Box<RawValue>>,
    pub has_more: bool,
    pub metadata: Vec<Record>,
}

impl Page {
    #[must_use]
    pub fn empty() -> Self {
        Self {
            receipts: Vec::new(),
            has_more: false,
            metadata: Vec::new(),
        }
    }
}

pub struct Record {
    pub kind: &'static str,
    pub key: String,
    pub json: Box<RawValue>,
}

/// Дополнительные записи доступны даже при частичном сбое или отмене.
pub struct Auxiliary {
    pub records: Vec<Record>,
    pub error: Option<Error>,
}
