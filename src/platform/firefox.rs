use crate::application::{FnsAuthenticator, FnsSession};
use crate::{Error, Result};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use playwright_rs::{
    Browser, BrowserContextOptions, LaunchOptions, Playwright, locator,
    protocol::WaitForFunctionOptions,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const FNS_ORIGIN: &str = "https://mco.nalog.ru";

pub struct FirefoxAuthenticator {
    origin: String,
}

impl Default for FirefoxAuthenticator {
    fn default() -> Self {
        Self {
            origin: FNS_ORIGIN.to_owned(),
        }
    }
}

impl FirefoxAuthenticator {
    /// Configures the origin hosting the login page.
    ///
    /// # Errors
    /// Returns an error when the address has no HTTP origin.
    pub fn new(origin: &str) -> Result<Self> {
        let url = url::Url::parse(origin)
            .map_err(|_| Error::Invalid("Некорректный адрес входа в ФНС"))?;
        if !matches!(url.scheme(), "https" | "http")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(Error::Invalid("Некорректный адрес входа в ФНС"));
        }
        Ok(Self {
            origin: url.origin().ascii_serialization(),
        })
    }

    async fn await_session(&self, browser: &Browser, phone: &str) -> Result<FnsSession> {
        let options = BrowserContextOptions::builder()
            .locale("ru-RU".into())
            .build();
        let context = browser
            .new_context_with_options(options)
            .await
            .map_err(browser_error)?;
        let page = context.new_page().await.map_err(browser_error)?;
        page.goto(&format!("{}/login", self.origin), None)
            .await
            .map_err(browser_error)?;
        // Locators wait for the real login form. The site handles verification and submits the form.
        page.locator(locator!("input[type='tel'], input[autocomplete='tel']"))
            .first()
            .fill(&format!("+{phone}"), None)
            .await
            .map_err(browser_error)?;
        let origin = serde_json::to_string(&self.origin)?;
        let expression = format!(
            r"() => {{
                if (location.origin !== {origin}) return false;
                const storage = localStorage.getItem('auth.token.store') === 'true'
                    ? localStorage : sessionStorage;
                const token = storage.getItem('auth.token');
                const sourceDeviceId = localStorage.getItem('sourceDeviceId');
                if (!token || !sourceDeviceId) return false;
                return {{ token, sourceDeviceId, refreshToken: storage.getItem('refresh.token'),
                    userAgent: navigator.userAgent }};
            }}"
        );
        let options = WaitForFunctionOptions::default()
            .timeout(600_000.0)
            .polling_interval(250.0);
        let handle = page
            .wait_for_function(&expression, options)
            .await
            .map_err(browser_error)?;
        let session: BrowserSession =
            serde_json::from_value(handle.json_value().await.map_err(browser_error)?)?;
        session.into_fns_session()
    }
}

#[async_trait::async_trait]
impl FnsAuthenticator for FirefoxAuthenticator {
    async fn sign_in(&self, phone: &str, cancel: &CancellationToken) -> Result<FnsSession> {
        let playwright = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Cancelled),
            driver = Playwright::launch() => driver.map_err(browser_error)?,
        };
        let firefox = playwright.firefox();
        let options = LaunchOptions::new().headless(false);
        let browser = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::Cancelled),
            browser = firefox.launch_with_options(options) => browser.map_err(browser_error),
        };
        let result = match browser {
            Ok(browser) => {
                let result = tokio::select! {
                    biased;
                    () = cancel.cancelled() => Err(Error::Cancelled),
                    session = self.await_session(&browser, phone) => session,
                };
                let close = browser.close().await.map_err(browser_error);
                result.and_then(|session| close.map(|()| session))
            }
            Err(error) => Err(error),
        };
        let shutdown = playwright.shutdown().await.map_err(browser_error);
        result.and_then(|session| shutdown.map(|()| session))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrowserSession {
    token: String,
    refresh_token: Option<String>,
    source_device_id: String,
    user_agent: String,
}

impl BrowserSession {
    fn into_fns_session(self) -> Result<FnsSession> {
        let account_id = account_id(&self.token)?;
        let device = json!({
            "sourceDeviceId": self.source_device_id,
            "sourceType": "WEB",
            "appVersion": "1.0.0",
            "metaDetails": {"userAgent": self.user_agent}
        });
        Ok(FnsSession::new(account_id, self.token).with_device(self.refresh_token, device))
    }
}

fn account_id(token: &str) -> Result<String> {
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

fn browser_error(error: playwright_rs::Error) -> Error {
    Error::Browser(Box::new(error))
}
