use super::{Client, decode};
use crate::{Error, Result};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Map, Value, json, value::RawValue};

#[derive(Deserialize)]
pub struct ObjectPage {
    pub data: Vec<Box<RawValue>>,
    pub has_more: bool,
}

#[derive(Deserialize)]
pub struct RemoteObject {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: Option<String>,
    #[serde(default)]
    pub properties: Map<String, Value>,
    pub space_id: Option<String>,
}

impl Client {
    /// Ищет объекты одного типа, сохраняя исходные записи без потерь.
    ///
    /// # Errors
    /// Сбой запроса или некорректная страница результатов.
    pub async fn search_page(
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

    /// Читает объект целиком по его идентификатору.
    ///
    /// # Errors
    /// Ошибка HTTP или разбора JSON.
    pub async fn object(&self, space: &str, id: &str) -> Result<Value> {
        let response = self
            .request(Method::GET, &["spaces", space, "objects", id], &[], None)
            .await?;
        decode(response).await
    }

    /// Проверяет явный признак архивации или удаления. Одного HTTP 404 недостаточно.
    ///
    /// # Errors
    /// Ошибка HTTP или разбора JSON.
    pub async fn explicitly_deleted(&self, space: &str, external_id: &str) -> Result<bool> {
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
