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
