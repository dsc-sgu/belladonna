use super::sync::SelectedConnection;
use super::{Application, SavedConnection};
use crate::drivers::fns::Archive;
use crate::{Error, Result};
use chrono::{DateTime, Local, Months, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// A confirmed account and the credentials for one isolated reading session.
#[derive(Serialize, Deserialize)]
pub struct FnsSession {
    account_id: String,
    token: String,
    refresh_token: Option<String>,
    device: Value,
    #[serde(skip)]
    next_request: Option<Instant>,
    #[serde(skip)]
    refreshed: bool,
}

impl FnsSession {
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

    pub(crate) fn replace_token(&mut self, token: String, refresh: Option<String>) {
        self.token = token;
        self.refreshed = true;
        if let Some(refresh) = refresh {
            self.refresh_token = Some(refresh);
        }
    }

    pub(crate) async fn pace(&mut self, interval: Duration) {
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

#[async_trait::async_trait]
pub trait FnsAuthenticator: Send + Sync {
    /// Opens a sign-in flow for the given phone and returns the confirmed session.
    async fn sign_in(&self, phone: &str, cancel: &CancellationToken) -> Result<FnsSession>;
}

#[async_trait::async_trait]
pub trait FnsReader: Send + Sync {
    /// Reads one offset of the account's receipt history, optionally from an inclusive date.
    async fn list_page(
        &self,
        session: &mut FnsSession,
        offset: usize,
        date_from: Option<NaiveDate>,
    ) -> Result<FnsPage>;

    /// Reads fiscal details if the provider made them available.
    async fn get_detail(
        &self,
        _session: &mut FnsSession,
        _receipt_key: &str,
    ) -> Result<Option<Box<RawValue>>> {
        Ok(None)
    }
    /// Reads account data that accompanies the receipt history.
    async fn read_auxiliary(
        &self,
        _session: &mut FnsSession,
        _cancel: &CancellationToken,
    ) -> FnsAuxiliary {
        FnsAuxiliary::default()
    }
}

pub struct FnsPage {
    pub receipts: Vec<Box<RawValue>>,
    pub has_more: bool,
    pub metadata: Vec<FnsRecord>,
}

impl FnsPage {
    #[must_use]
    pub fn empty() -> Self {
        Self {
            receipts: Vec::new(),
            has_more: false,
            metadata: Vec::new(),
        }
    }
}

pub struct FnsRecord {
    pub kind: &'static str,
    pub key: String,
    pub json: Box<RawValue>,
}

#[derive(Default)]
pub struct FnsAuxiliary {
    pub records: Vec<FnsRecord>,
    pub error: Option<Error>,
}

#[derive(serde::Serialize, sqlx::FromRow)]
pub struct FnsSourceRecord {
    pub kind: String,
    pub key: String,
    pub payload_json: String,
}

#[derive(Clone)]
pub(crate) struct FnsPorts {
    pub(super) auth: Arc<dyn FnsAuthenticator>,
    pub(super) reader: Arc<dyn FnsReader>,
}

pub(crate) struct SourceFailure {
    pub(crate) error: Error,
    pub(crate) applied: bool,
}

impl Application {
    #[must_use]
    pub fn with_fns(mut self, auth: Arc<dyn FnsAuthenticator>, reader: Arc<dyn FnsReader>) -> Self {
        self.fns = Some(FnsPorts { auth, reader });
        self
    }

    /// Configures a connection that will confirm its account on the first sign-in.
    ///
    /// # Errors
    /// Returns an error when the phone, name or database is invalid.
    pub async fn add_live_fns(&self, name: &str, phone: &str) -> Result<String> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("Укажите название подключения"));
        }
        let phone = normalize_phone(phone)?;
        self.store.insert_live_fns(name, &phone, None).await
    }

    /// Validates and stores a manually supplied FNS access token for a new or existing connection.
    ///
    /// # Errors
    /// Returns an error for an invalid token, a different account, a running sync or a storage failure.
    pub async fn save_fns_token(
        &self,
        connection: Option<(&str, i64)>,
        name: &str,
        phone: &str,
        token: &str,
    ) -> Result<SavedConnection> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("Укажите название подключения"));
        }
        let phone = normalize_phone(phone)?;
        let token = token.trim();
        let token = token.strip_prefix("Bearer ").unwrap_or(token).trim();
        let account = crate::drivers::fns::account_id(token)
            .map_err(|_| Error::Invalid("Некорректный токен доступа ФНС"))?;
        let _lock = self.acquire_sync_lock().await?;
        let fns = self
            .fns
            .as_ref()
            .ok_or(Error::Invalid("Живой драйвер ФНС недоступен"))?;
        let mut session = FnsSession::new(account, token.to_owned());
        fns.reader.list_page(&mut session, 0, None).await?;
        let reference = self
            .secrets
            .put(&serde_json::to_string(&(&phone, &session))?)
            .await?;
        let result = match connection {
            Some((id, revision)) => self
                .store
                .edit_fns_token(id, revision, name, &phone, session.account_id(), &reference)
                .await
                .map(|previous| {
                    (
                        SavedConnection {
                            connection_id: id.to_owned(),
                            config_revision: revision + 1,
                        },
                        previous,
                    )
                }),
            None => self
                .store
                .insert_live_fns(name, &phone, Some(&reference))
                .await
                .map(|id| {
                    (
                        SavedConnection {
                            connection_id: id,
                            config_revision: 1,
                        },
                        None,
                    )
                }),
        };
        let (saved, previous) = match result {
            Ok(saved) => saved,
            Err(error) => {
                self.secrets.remove(&reference).await?;
                return Err(error);
            }
        };
        if let Some(previous) = previous {
            self.secrets.remove(&previous).await?;
        }
        Ok(saved)
    }

    /// Reads the raw records in the local archive of a configured FNS connection.
    ///
    /// # Errors
    /// Returns an error if the connection is absent or the archive cannot be read.
    pub async fn get_fns_source_records(&self, id: &str) -> Result<Vec<FnsSourceRecord>> {
        self.store.fns_source_records(id).await
    }

    pub(crate) async fn read_fns(
        &self,
        source: &SelectedConnection,
        run: &str,
        resolved_id: &mut String,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), SourceFailure> {
        let phone = source.settings_json["phone"]
            .as_str()
            .ok_or_else(|| SourceFailure {
                error: Error::Invalid("Для архивного подключения используйте import fns-archive"),
                applied: false,
            })?;
        let mut applied = false;
        self.read_fns_with_session(source, run, phone, resolved_id, cancel, &mut applied)
            .await
            .map_err(|error| SourceFailure { error, applied })
    }

    async fn read_fns_with_session(
        &self,
        source: &SelectedConnection,
        run: &str,
        phone: &str,
        resolved_id: &mut String,
        cancel: &CancellationToken,
        applied: &mut bool,
    ) -> Result<()> {
        let fns = self
            .fns
            .as_ref()
            .ok_or(Error::Invalid("Живой драйвер ФНС недоступен"))?;
        if let Some(mut session) = self.load_fns_session(source, phone).await? {
            let (id, previous) = self
                .store
                .confirm_fns_scope(source, session.account_id(), run, true)
                .await?;
            *resolved_id = id;
            if let Some(previous) = previous {
                self.secrets.remove(&previous).await?;
            }
            let result = self
                .read_fns_pages(fns, &mut session, resolved_id, cancel, applied)
                .await;
            if !matches!(result, Err(Error::FnsSessionExpired)) {
                if session.refreshed {
                    self.save_fns_session(resolved_id, phone, &session).await?;
                }
                return result;
            }
            self.forget_fns_session(resolved_id, phone).await?;
        }

        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut session = fns.auth.sign_in(phone, cancel).await?;
        if session.account_id().trim().is_empty() {
            return Err(Error::Invalid("ФНС не подтвердила ID аккаунта"));
        }
        let (id, previous) = self
            .store
            .confirm_fns_scope(source, session.account_id(), run, false)
            .await?;
        *resolved_id = id;
        if let Some(previous) = previous {
            self.secrets.remove(&previous).await?;
        }
        self.save_fns_session(resolved_id, phone, &session).await?;
        let result = self
            .read_fns_pages(fns, &mut session, resolved_id, cancel, applied)
            .await;
        if matches!(result, Err(Error::FnsSessionExpired)) {
            self.forget_fns_session(resolved_id, phone).await?;
        } else if session.refreshed {
            self.save_fns_session(resolved_id, phone, &session).await?;
        }
        result
    }

    async fn load_fns_session(
        &self,
        source: &SelectedConnection,
        phone: &str,
    ) -> Result<Option<FnsSession>> {
        let Some(reference) = &source.credential_ref else {
            return Ok(None);
        };
        let Some(value) = self.secrets.find(reference).await? else {
            return Ok(None);
        };
        let Ok((saved_phone, session)) = serde_json::from_str::<(String, FnsSession)>(&value)
        else {
            return Ok(None);
        };
        Ok((saved_phone == phone
            && !session.token().is_empty()
            && source
                .external_scope_id
                .as_deref()
                .is_none_or(|scope| scope == session.account_id()))
        .then_some(session))
    }

    async fn save_fns_session(&self, id: &str, phone: &str, session: &FnsSession) -> Result<()> {
        let reference = self
            .secrets
            .put(&serde_json::to_string(&(phone, session))?)
            .await?;
        match self
            .store
            .replace_fns_session(id, phone, Some(&reference))
            .await
        {
            Ok(Some(previous)) => self.secrets.remove(&previous).await,
            Ok(None) => Ok(()),
            Err(error) => {
                self.secrets.remove(&reference).await?;
                Err(error)
            }
        }
    }

    async fn forget_fns_session(&self, id: &str, phone: &str) -> Result<()> {
        if let Some(previous) = self.store.replace_fns_session(id, phone, None).await? {
            self.secrets.remove(&previous).await?;
        }
        Ok(())
    }

    async fn read_fns_pages(
        &self,
        fns: &FnsPorts,
        session: &mut FnsSession,
        source_id: &str,
        cancel: &CancellationToken,
        applied: &mut bool,
    ) -> Result<()> {
        let started_at = Utc::now().timestamp_millis();
        let date_from = self
            .store
            .last_fns_scan_start(source_id)
            .await?
            .map(|previous| {
                DateTime::from_timestamp_millis(previous.min(started_at))
                    .and_then(|date| {
                        date.with_timezone(&Local)
                            .date_naive()
                            .checked_sub_months(Months::new(1))
                    })
                    .ok_or(Error::Invalid("Не удалось вычислить начало периода ФНС"))
            })
            .transpose()?;
        let known_details = self.store.known_fns_details(source_id).await?;
        let mut detail_error = None;
        let mut detail_diagnostics = Vec::new();
        let mut offset = 0usize;
        let mut seen = HashSet::new();
        loop {
            let page = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Error::Cancelled),
                page = fns.reader.list_page(session, offset, date_from) => page?,
            };
            let count = page.receipts.len();
            if page.has_more && count == 0 {
                return Err(Error::Invalid("ФНС вернула пустую промежуточную страницу"));
            }
            let mut rows = BTreeMap::new();
            for record in page.receipts {
                let key = Archive::receipt_key(&record)?;
                if !seen.insert(key.clone()) {
                    return Err(Error::Invalid("Страницы истории ФНС пересеклись"));
                }
                rows.insert(key, record);
            }
            if !rows.is_empty() || !page.metadata.is_empty() {
                let mut details = BTreeMap::new();
                let mut reading_error = None;
                for key in rows.keys().filter(|key| !known_details.contains(*key)) {
                    let result = tokio::select! {
                        biased;
                        () = cancel.cancelled() => return Err(Error::Cancelled),
                        result = fns.reader.get_detail(session, key) => result,
                    };
                    match result {
                        Ok(Some(detail)) => {
                            details.insert(key.clone(), detail);
                        }
                        Ok(None) => {}
                        Err(error @ Error::FnsPayload { .. }) => {
                            detail_error.get_or_insert(error);
                        }
                        Err(Error::FnsDetailDiagnostics(mut reports)) => {
                            detail_diagnostics.append(&mut reports);
                        }
                        Err(error) => {
                            reading_error = Some(error);
                            break;
                        }
                    }
                }
                let archive = Archive::from_page(rows, details);
                self.store
                    .apply_fns_archive(source_id, &archive, &page.metadata)
                    .await?;
                *applied = true;
                if let Some(error) = reading_error {
                    return Err(error);
                }
            }
            if !page.has_more {
                break;
            }
            offset = offset
                .checked_add(count)
                .ok_or(Error::Invalid("Превышен размер истории ФНС"))?;
        }
        if detail_error.is_none() && detail_diagnostics.is_empty() {
            self.store.mark_fns_scan(source_id, started_at).await?;
        }
        let additional = fns.reader.read_auxiliary(session, cancel).await;
        if !additional.records.is_empty() {
            self.store
                .save_fns_metadata(source_id, &additional.records)
                .await?;
            *applied = true;
        }
        if !detail_diagnostics.is_empty() {
            return Err(Error::FnsDetailDiagnostics(detail_diagnostics));
        }
        additional.error.or(detail_error).map_or(Ok(()), Err)
    }
}

pub(super) fn normalize_phone(phone: &str) -> Result<String> {
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    let normalized = match digits.as_bytes() {
        [b'7', ..] if digits.len() == 11 => digits,
        [b'8', ..] if digits.len() == 11 => format!("7{}", &digits[1..]),
        _ if digits.len() == 10 => format!("7{digits}"),
        _ => return Err(Error::Invalid("Укажите российский номер телефона")),
    };
    Ok(normalized)
}
