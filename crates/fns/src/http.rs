use crate::{Auxiliary, Diagnostic, Error, Page, Record, Result, Session};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::NaiveDate;
use reqwest::{Client as HttpClient, Response, StatusCode, header};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::Url;

const LIMIT: usize = 10;
const INTERVAL: Duration = Duration::from_millis(300);
const DETAIL_ENDPOINT: &str = "/api/v1/receipt/fiscal_data";
const REFRESH_ENDPOINT: &str = "/api/v1/auth/token";
const DIAGNOSTIC_BODY_LIMIT: usize = 8_192;

pub struct Client {
    client: HttpClient,
    origin: Url,
}

impl Client {
    /// Configures the FNS endpoint used by an authenticated session.
    ///
    /// # Errors
    /// Returns an error if the endpoint or HTTP client cannot be configured.
    pub fn new(origin: &str) -> Result<Self> {
        let origin =
            Url::parse(origin).map_err(|_| Error::Invalid("Некорректный адрес API ФНС"))?;
        if !matches!(origin.scheme(), "https" | "http")
            || origin.host().is_none()
            || !origin.username().is_empty()
            || origin.password().is_some()
        {
            return Err(Error::Invalid("Некорректный адрес API ФНС"));
        }
        let client = HttpClient::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(http_error)?;
        Ok(Self { client, origin })
    }

    async fn request(
        &self,
        session: &mut Session,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Response> {
        let response = self.send(session, path, body, true).await?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let Some(refresh) = session.refresh_token() else {
            return Err(Error::SessionExpired);
        };
        let request = json!({"refreshToken": refresh, "deviceInfo": session.device()});
        let updated = self
            .send(session, REFRESH_ENDPOINT, Some(&request), false)
            .await?;
        if matches!(
            updated.status(),
            StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Err(Error::SessionExpired);
        }
        let updated: RefreshedToken = require_success(updated, session, Some(&Value::Null))
            .await?
            .json()
            .await
            .map_err(http_error)?;
        if super::account_id(&updated.token)? != session.account_id() {
            return Err(Error::AccountMismatch);
        }
        session.replace_token(updated.token, updated.refresh_token);
        let response = self.send(session, path, body, true).await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(Error::SessionExpired);
        }
        Ok(response)
    }

    async fn send(
        &self,
        session: &mut Session,
        path: &str,
        body: Option<&Value>,
        authenticated: bool,
    ) -> Result<Response> {
        session.pace(INTERVAL).await;
        let endpoint = self
            .origin
            .join(path)
            .map_err(|_| Error::Invalid("Некорректный путь API ФНС"))?;
        let mut request = if let Some(value) = body {
            self.client.post(endpoint).json(value)
        } else {
            self.client.get(endpoint)
        };
        request = request
            .header(
                header::ACCEPT,
                if path.ends_with("/image") || path.ends_with("/image/full") {
                    "image/*"
                } else {
                    "application/json"
                },
            )
            .header(header::ORIGIN, self.origin.origin().ascii_serialization())
            .header(header::REFERER, self.origin.as_str());
        if let Some(user_agent) = session.device()["metaDetails"]["userAgent"].as_str() {
            request = request.header(header::USER_AGENT, user_agent);
        }
        if authenticated {
            request = request.bearer_auth(session.token());
        }
        request.send().await.map_err(http_error)
    }
    async fn archive_auxiliary(
        &self,
        session: &mut Session,
        records: &mut Vec<Record>,
    ) -> Result<()> {
        for (key, path) in [
            ("profile", "/api/v1/user/profile"),
            ("identifiers", "/api/v1/identifiers"),
            ("notificationCount", "/api/v1/notification/count"),
            ("partners", "/api/v1/partner"),
        ] {
            let raw: Box<RawValue> =
                require_success(self.request(session, path, None).await?, session, None)
                    .await?
                    .json()
                    .await
                    .map_err(http_error)?;
            let images = if key == "partners" {
                Some(crate::archive::decode::<Partners>(
                    &raw,
                    "список партнёров",
                )?)
            } else {
                None
            };
            records.push(Record {
                kind: "account",
                key: key.to_owned(),
                json: raw,
            });
            if let Some(partners) = images {
                self.archive_partner_images(session, records, partners)
                    .await?;
            }
        }
        self.archive_notifications(session, records).await
    }

    async fn archive_partner_images(
        &self,
        session: &mut Session,
        records: &mut Vec<Record>,
        partners: Partners,
    ) -> Result<()> {
        for item in partners.partners {
            let Some(code) = item.partner_code.filter(|code| {
                !code.is_empty()
                    && code
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            }) else {
                continue;
            };
            for size in ["image", "image/full"] {
                let key = format!("{code}/{size}");
                let path = format!("/api/v1/partner/{key}");
                let response = self.request(session, &path, None).await?;
                if matches!(
                    response.status(),
                    StatusCode::NO_CONTENT | StatusCode::NOT_FOUND | StatusCode::GONE
                ) {
                    continue;
                }
                let response = require_success(response, session, None).await?;
                let content_type = response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .filter(|value| value.starts_with("image/"))
                    .ok_or(Error::Invalid("ФНС вернула неожиданный формат изображения"))?
                    .to_owned();
                let bytes = response.bytes().await.map_err(http_error)?;
                records.push(metadata_record(
                    "partnerImages",
                    key,
                    &format!("data:{content_type};base64,{}", STANDARD.encode(bytes)),
                )?);
            }
        }
        Ok(())
    }

    async fn archive_notifications(
        &self,
        session: &mut Session,
        records: &mut Vec<Record>,
    ) -> Result<()> {
        let mut offset = 0usize;
        loop {
            let path = format!("/api/v1/notification/list?limit={LIMIT}&offset={offset}");
            let page: Notifications =
                require_success(self.request(session, &path, None).await?, session, None)
                    .await?
                    .json()
                    .await
                    .map_err(http_error)?;
            let keys = collect_named_records(records, "notifications", page.content)?;
            records.push(metadata_record(
                "notificationPageMetadata",
                offset.to_string(),
                &json!({"metadata": page.metadata, "keys": keys, "hasMore": page.has_more}),
            )?);
            if !page.has_more {
                return Ok(());
            }
            let step = page
                .metadata
                .get("currentLimit")
                .and_then(Value::as_u64)
                .and_then(|limit| usize::try_from(limit).ok())
                .unwrap_or(keys.len());
            if step == 0 || keys.is_empty() {
                return Err(Error::Invalid("Некорректная страница уведомлений ФНС"));
            }
            offset = offset
                .checked_add(step)
                .ok_or(Error::Invalid("Превышен размер истории уведомлений"))?;
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptPage {
    receipts: Vec<Box<RawValue>>,
    has_more: bool,
    #[serde(default)]
    brands: Vec<Box<RawValue>>,
    #[serde(flatten)]
    metadata: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptDate {
    created_date: String,
}

fn receipt_date(raw: &RawValue) -> Result<NaiveDate> {
    let header: ReceiptDate = crate::archive::decode(raw, "дата заголовка чека")?;
    let date = header.created_date.split('T').next().unwrap_or_default();
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| Error::Invalid("Некорректная дата заголовка чека ФНС"))
}

#[derive(Deserialize)]
struct Partners {
    partners: Vec<Partner>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Partner {
    partner_code: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Notifications {
    content: Vec<Box<RawValue>>,
    has_more: bool,
    #[serde(flatten)]
    metadata: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefreshedToken {
    token: String,
    refresh_token: Option<String>,
}

impl Client {
    /// Читает одну страницу чеков, начиная с указанного смещения.
    ///
    /// # Errors
    /// Ошибка сессии, запроса или данных страницы.
    pub async fn list_page(
        &self,
        session: &mut Session,
        offset: usize,
        date_from: Option<NaiveDate>,
    ) -> Result<Page> {
        let body = json!({
            "limit": LIMIT, "offset": offset, "dateFrom": date_from, "dateTo": null,
            "orderBy": "CREATED_DATE:DESC", "inn": null, "kktOwner": "",
        });
        let page: ReceiptPage = require_success(
            self.request(session, "/api/v1/receipt", Some(&body))
                .await?,
            session,
            Some(&body),
        )
        .await?
        .json()
        .await
        .map_err(http_error)?;
        let mut metadata = Vec::new();
        let brand_ids = collect_named_records(&mut metadata, "brands", page.brands)?;
        let mut receipts = Vec::new();
        let mut keys = Vec::new();
        let mut has_more = page.has_more;
        for record in page.receipts {
            if let Some(cutoff) = date_from
                && receipt_date(&record)? < cutoff
            {
                // Stop following offsets once the descending list crosses the cutoff.
                has_more = false;
                continue;
            }
            keys.push(super::Archive::receipt_key(&record)?);
            receipts.push(record);
        }
        metadata.push(metadata_record("receiptPageMetadata", offset.to_string(),
            &json!({"metadata": page.metadata, "keys": keys, "brandIds": brand_ids, "hasMore": page.has_more}))?);
        Ok(Page {
            receipts,
            has_more,
            metadata,
        })
    }

    /// Запрашивает доступные фискальные данные чека.
    ///
    /// # Errors
    /// Ошибка сессии, запроса или формата детализации.
    pub async fn get_detail(
        &self,
        session: &mut Session,
        receipt_key: &str,
    ) -> Result<Option<Box<RawValue>>> {
        let body = json!({"key": receipt_key});
        let response = self.request(session, DETAIL_ENDPOINT, Some(&body)).await?;
        if matches!(
            response.status(),
            StatusCode::NO_CONTENT
                | StatusCode::NOT_FOUND
                | StatusCode::GONE
                | StatusCode::UNPROCESSABLE_ENTITY
        ) {
            return Ok(None);
        }
        let status = response.status().as_u16();
        let bytes = require_success(response, session, Some(&body))
            .await?
            .bytes()
            .await
            .map_err(http_error)?;
        parse_detail(&bytes).map_err(|reason| {
            let reason = diagnostic_body(reason.as_bytes(), session);
            Error::Detail(Box::new(Diagnostic {
                method: "POST",
                endpoint: DETAIL_ENDPOINT.to_owned(),
                request: body,
                status,
                response: diagnostic_body(&bytes, session),
                reason,
            }))
        })
    }
    /// Собирает дополнительные записи до завершения, ошибки или отмены.
    pub async fn read_auxiliary(
        &self,
        session: &mut Session,
        cancel: &CancellationToken,
    ) -> Auxiliary {
        let mut records = Vec::new();
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::Cancelled),
            result = self.archive_auxiliary(session, &mut records) => result,
        };
        Auxiliary {
            records,
            error: result.err(),
        }
    }
}

fn parse_detail(bytes: &[u8]) -> std::result::Result<Option<Box<RawValue>>, String> {
    let raw: Box<RawValue> = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if raw.get() == "null" {
        return Ok(None);
    }
    let value: Value = serde_json::from_str(raw.get()).map_err(|error| error.to_string())?;
    if !value.is_object()
        || (value.get("items").and_then(Value::as_array).is_none()
            && value.get("fiscalDriveNumber").is_none()
            && value.get("fiscalDocumentNumber").is_none())
    {
        return Err("Ответ не содержит массива позиций или фискальных реквизитов".into());
    }
    let mut deserializer = serde_json::Deserializer::from_str(raw.get());
    serde_path_to_error::deserialize::<_, crate::archive::Detail>(&mut deserializer)
        .map_err(|error| error.to_string())?;
    Ok(Some(raw))
}

fn collect_named_records(
    records: &mut Vec<Record>,
    kind: &'static str,
    entries: Vec<Box<RawValue>>,
) -> Result<Vec<String>> {
    entries
        .into_iter()
        .map(|json| {
            let value: Value = serde_json::from_str(json.get())?;
            let key = match &value["id"] {
                Value::String(id) if !id.is_empty() => id.clone(),
                Value::Number(id) => id.to_string(),
                _ => return Err(Error::Invalid("ФНС вернула запись без ID")),
            };
            records.push(Record {
                kind,
                key: key.clone(),
                json,
            });
            Ok(key)
        })
        .collect()
}

fn metadata_record(
    kind: &'static str,
    key: String,
    data: &impl serde::Serialize,
) -> Result<Record> {
    Ok(Record {
        kind,
        key,
        json: serde_json::value::to_raw_value(data)?,
    })
}

async fn require_success(
    mut response: Response,
    session: &Session,
    body: Option<&Value>,
) -> Result<Response> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    let url = response.url();
    let endpoint = &url[url::Position::BeforePath..url::Position::AfterQuery];
    let authentication = endpoint == REFRESH_ENDPOINT;
    let endpoint = endpoint.to_owned();
    let mut bytes = Vec::new();
    if !authentication {
        // Read far enough to redact a token that straddles the display limit.
        let lookahead = session
            .token()
            .len()
            .max(session.refresh_token().map_or(0, str::len));
        let limit = DIAGNOSTIC_BODY_LIMIT.saturating_add(lookahead);
        while bytes.len() < limit {
            let Ok(Some(chunk)) = response.chunk().await else {
                break;
            };
            let remaining = limit - bytes.len();
            bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        }
    }
    Err(Error::HttpStatus(Box::new(Diagnostic {
        method: if body.is_some() { "POST" } else { "GET" },
        endpoint,
        request: body.cloned().unwrap_or(Value::Null),
        status: status.as_u16(),
        response: diagnostic_body(&bytes, session),
        reason: if authentication {
            "ФНС отклонила обновление сессии".to_owned()
        } else {
            "ФНС отклонила запрос".to_owned()
        },
    })))
}

fn diagnostic_body(bytes: &[u8], session: &Session) -> String {
    let mut body = String::from_utf8_lossy(bytes).into_owned();
    for token in [Some(session.token()), session.refresh_token()]
        .into_iter()
        .flatten()
    {
        if !token.is_empty() {
            body = body.replace(token, "[скрыто]");
        }
    }
    if body.len() > DIAGNOSTIC_BODY_LIMIT {
        let mut end = DIAGNOSTIC_BODY_LIMIT;
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        body.truncate(end);
        body.push_str("\n[ответ сокращён]");
    }
    body
}

fn http_error(error: reqwest::Error) -> Error {
    Error::Http(Box::new(error))
}
