use super::{AnytypeClient, decode};
use crate::{Error, Result};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Map, Value, json, value::RawValue};

#[derive(Deserialize)]
pub(crate) struct ObjectPage {
    pub(crate) data: Vec<Box<RawValue>>,
    pub(crate) has_more: bool,
}

#[derive(Deserialize)]
pub(crate) struct RemoteObject {
    pub(crate) id: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) properties: Map<String, Value>,
    pub(crate) space_id: Option<String>,
}

impl AnytypeClient {
    pub(crate) async fn search_page(
        &self,
        space: &str,
        kind: &str,
        fields: &[&str],
        offset: usize,
    ) -> Result<ObjectPage> {
        let response = self
            .request(
                Method::POST,
                &["spaces", space, "search"],
                &[("offset", offset), ("limit", super::PAGE_SIZE)],
                Some(&json!({"type":kind, "fields":fields})),
            )
            .await?;
        let page: ObjectPage = decode(response).await?;
        if page.has_more && page.data.is_empty() {
            return Err(Error::Invalid(
                "Anytype вернул пустую промежуточную страницу",
            ));
        }
        Ok(page)
    }
}

impl AnytypeClient {
    pub(crate) async fn explicitly_deleted(&self, space: &str, external_id: &str) -> Result<bool> {
        let response = self
            .request(
                Method::GET,
                &["spaces", space, "objects", external_id],
                &[],
                None,
            )
            .await?;
        let status = response.status().as_u16();
        match status {
            404 => Ok(false),
            409 | 410 => {
                let body: Value = response.json().await.map_err(super::http_error)?;
                Ok(matches!(
                    (status, body["code"].as_str()),
                    (409, Some("object_archived")) | (410, Some("object_deleted"))
                ))
            }
            _ => {
                let body: Value = decode(response).await?;
                Ok(body["archived"] == true || body["properties"]["is_archived"] == true)
            }
        }
    }
}
