use crate::{Error, Result};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

/// A confirmed account and the credentials for one isolated reading session.
#[derive(Serialize, Deserialize)]
pub struct Session {
    account_id: String,
    token: String,
    refresh_token: Option<String>,
    device: Value,
    #[serde(skip)]
    next_request: Option<Instant>,
    #[serde(skip)]
    refreshed: bool,
}

impl Session {
    #[must_use]
    pub fn new(account_id: String, token: String) -> Self {
        Self {
            account_id,
            token,
            refresh_token: None,
            device: Value::Null,
            next_request: None,
            refreshed: false,
        }
    }

    /// Изменились ли учётные данные после загрузки сессии.
    #[must_use]
    pub fn refreshed(&self) -> bool {
        self.refreshed
    }

    #[must_use]
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }
    /// Attaches refresh credentials and the device information issued at sign-in.
    #[must_use]
    pub fn with_device(mut self, refresh: Option<String>, device: Value) -> Self {
        self.refresh_token = refresh;
        self.device = device;
        self
    }

    pub(super) fn replace_token(&mut self, token: String, refresh: Option<String>) {
        self.token = token;
        self.refreshed = true;
        if let Some(refresh) = refresh {
            self.refresh_token = Some(refresh);
        }
    }

    pub(super) async fn pace(&mut self, interval: Duration) {
        if let Some(next) = self.next_request {
            tokio::time::sleep_until(next).await;
        }
        self.next_request = Some(Instant::now() + interval);
    }

    #[must_use]
    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_deref()
    }

    #[must_use]
    pub fn device(&self) -> &Value {
        &self.device
    }
}

/// Извлекает идентификатор из уже полученного токена, не проверяя подпись.
///
/// # Errors
/// В токене нет идентификатора аккаунта или его невозможно прочитать.
pub fn account_id(token: &str) -> Result<String> {
    let invalid = || Error::Invalid("Не удалось определить ID аккаунта ФНС");
    let payload = token.split('.').nth(1).ok_or_else(invalid)?;
    let payload = URL_SAFE_NO_PAD.decode(payload).map_err(|_| invalid())?;
    let payload: Value = serde_json::from_slice(&payload).map_err(|_| invalid())?;
    let subject = match &payload["sub"] {
        Value::String(text) => serde_json::from_str(text).map_err(|_| invalid())?,
        value => value.clone(),
    };
    match &subject["id"] {
        Value::String(id) if !id.trim().is_empty() => Ok(id.clone()),
        Value::Number(id) => Ok(id.to_string()),
        _ => Err(invalid()),
    }
}
