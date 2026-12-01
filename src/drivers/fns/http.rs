use crate::application::{FnsPage, FnsReader, FnsSession};
use crate::{Error, Result};
use reqwest::{Client, Response, StatusCode, header};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::time::Duration;
use url::Url;

const LIMIT: usize = 10;
const INTERVAL: Duration = Duration::from_millis(300);

pub struct FnsHttpReader {
    client: Client,
    origin: Url,
}

impl FnsHttpReader {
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
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(http_error)?;
        Ok(Self { client, origin })
    }

    async fn request(
        &self,
        session: &mut FnsSession,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Response> {
        let response = self.send(session, path, body, true).await?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let Some(refresh) = session.refresh_token() else {
            return Ok(response);
        };
        let request = json!({"refreshToken": refresh, "deviceInfo": session.device()});
        let updated = self
            .send(session, "/api/v1/auth/token", Some(&request), false)
            .await?;
        let updated: RefreshedToken = require_success(updated)?.json().await.map_err(http_error)?;
        if super::account_id(&updated.token)? != session.account_id() {
            return Err(Error::AccountMismatch);
        }
        session.replace_token(updated.token, updated.refresh_token);
        self.send(session, path, body, true).await
    }

    async fn send(
        &self,
        session: &mut FnsSession,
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
            .header(header::ACCEPT, "application/json")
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
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptPage {
    receipts: Vec<Box<RawValue>>,
    has_more: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefreshedToken {
    token: String,
    refresh_token: Option<String>,
}

#[async_trait::async_trait]
impl FnsReader for FnsHttpReader {
    async fn list_page(&self, session: &mut FnsSession, offset: usize) -> Result<FnsPage> {
        let body = json!({
            "limit": LIMIT, "offset": offset, "dateFrom": null, "dateTo": null,
            "orderBy": "CREATED_DATE:DESC", "inn": null, "kktOwner": "",
        });
        let page: ReceiptPage = require_success(
            self.request(session, "/api/v1/receipt", Some(&body))
                .await?,
        )?
        .json()
        .await
        .map_err(http_error)?;
        Ok(FnsPage {
            receipts: page.receipts,
            has_more: page.has_more,
        })
    }

    async fn get_detail(
        &self,
        session: &mut FnsSession,
        receipt_key: &str,
    ) -> Result<Option<Box<RawValue>>> {
        let body = json!({"key": receipt_key});
        let response = self
            .request(session, "/api/v1/receipt/fiscal_data", Some(&body))
            .await?;
        if matches!(
            response.status(),
            StatusCode::NO_CONTENT
                | StatusCode::NOT_FOUND
                | StatusCode::GONE
                | StatusCode::UNPROCESSABLE_ENTITY
        ) {
            return Ok(None);
        }
        let raw: Box<RawValue> = require_success(response)?
            .json()
            .await
            .map_err(http_error)?;
        if raw.get() == "null" {
            return Ok(None);
        }
        let value: Value = serde_json::from_str(raw.get())?;
        if !value.is_object()
            || (value.get("items").is_none()
                && value.get("fiscalDriveNumber").is_none()
                && value.get("fiscalDocumentNumber").is_none())
        {
            return Err(Error::Invalid("ФНС вернула неожиданный формат детализации"));
        }
        Ok(Some(raw))
    }
}

fn require_success(response: Response) -> Result<Response> {
    if response.status().is_success() {
        return Ok(response);
    }
    Err(Error::ProviderStatus {
        provider: "ФНС",
        status: response.status().as_u16(),
    })
}

fn http_error(error: reqwest::Error) -> Error {
    Error::Http {
        provider: "ФНС",
        source: Box::new(error),
    }
}
