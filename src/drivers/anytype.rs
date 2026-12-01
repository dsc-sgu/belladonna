pub(crate) mod reader;
pub(crate) mod writer;

use crate::application::{AnytypeField, AnytypeSpace, AnytypeType};
use crate::{Error, Result};
use reqwest::{Client, Method, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::time::Duration;
use url::Url;

pub(crate) struct AnytypeClient {
    http: Client,
    base: Url,
    token: String,
}

const PAGE_SIZE: usize = 100;

#[derive(Deserialize)]
struct Page<T> {
    data: Vec<T>,
    has_more: bool,
}

#[derive(Deserialize)]
struct TypeDocument {
    icon: Option<Value>,
    type_settings: TypeSettings,
}

#[derive(Deserialize)]
struct TypeSettings {
    #[serde(default)]
    property_definitions: Vec<AnytypeField>,
}

impl AnytypeClient {
    pub(crate) fn new(base: &str, token: String) -> Result<Self> {
        let base = Self::base_url(base)?;
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(http_error)?;
        Ok(Self { http, base, token })
    }

    pub(crate) fn base_url(value: &str) -> Result<Url> {
        let url =
            Url::parse(value).map_err(|_| Error::Invalid("Некорректный адрес API Anytype"))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(Error::Invalid("Укажите базовый адрес API Anytype"));
        }
        Ok(url)
    }

    pub(crate) async fn spaces(&self) -> Result<Vec<AnytypeSpace>> {
        self.list(&["spaces"]).await
    }

    pub(crate) async fn types(&self, space: &str) -> Result<Vec<AnytypeType>> {
        let mut types: Vec<AnytypeType> = self.list(&["spaces", space, "types"]).await?;
        for entry in &mut types {
            entry.icon = self.type_document(space, &entry.key).await?.icon;
        }
        Ok(types)
    }

    pub(crate) async fn fields(&self, space: &str, key: &str) -> Result<Vec<AnytypeField>> {
        let mut fields = self
            .type_document(space, key)
            .await?
            .type_settings
            .property_definitions;
        if !fields.iter().any(|field| field.key == "name") {
            fields.insert(
                0,
                AnytypeField {
                    key: "name".into(),
                    name: "Название".into(),
                    format: "text".into(),
                },
            );
        }
        Ok(fields)
    }

    async fn type_document(&self, space: &str, key: &str) -> Result<TypeDocument> {
        let response = self
            .request(Method::GET, &["spaces", space, "types", key], &[], None)
            .await?;
        decode(response).await
    }

    async fn list<T: DeserializeOwned>(&self, path: &[&str]) -> Result<Vec<T>> {
        let mut entries = Vec::new();
        loop {
            let query = [("offset", entries.len()), ("limit", PAGE_SIZE)];
            let response = self.request(Method::GET, path, &query, None).await?;
            let page: Page<T> = decode(response).await?;
            if page.has_more && page.data.is_empty() {
                return Err(Error::Invalid(
                    "Anytype вернул пустую промежуточную страницу",
                ));
            }
            entries.extend(page.data);
            if !page.has_more {
                return Ok(entries);
            }
        }
    }

    pub(crate) async fn request(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, usize)],
        body: Option<&Value>,
    ) -> Result<Response> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| Error::Invalid("Некорректный адрес API Anytype"))?
            .clear()
            .push("v2")
            .extend(path.iter().copied());
        let mut request = self
            .http
            .request(method, url)
            .bearer_auth(&self.token)
            .query(query);
        if let Some(body) = body {
            request = request.json(body);
        }
        request.send().await.map_err(http_error)
    }
}

pub(crate) async fn decode<T: DeserializeOwned>(response: Response) -> Result<T> {
    let status = response.status();
    if !status.is_success() {
        return Err(Error::ProviderStatus {
            provider: "Anytype",
            status: status.as_u16(),
        });
    }
    response.json().await.map_err(http_error)
}

fn http_error(error: reqwest::Error) -> Error {
    Error::Http {
        provider: "Anytype",
        source: Box::new(error),
    }
}
