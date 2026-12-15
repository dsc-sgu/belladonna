use crate::Client;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Ошибки изменения объекта. При неопределённом результате нельзя слепо повторять создание.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("Anytype отклонил изменение")]
    Rejected(Option<Value>),
    #[error("Результат изменения в Anytype неизвестен")]
    Unknown(Option<Value>),
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

impl Client {
    /// Создаёт объект и возвращает его ID.
    ///
    /// # Errors
    /// Сервер отклонил изменение или создание нельзя подтвердить.
    pub async fn create_object(
        &self,
        space: &str,
        kind: &str,
        fields: &Map<String, Value>,
    ) -> Result<String, WriteError> {
        let mut fields = fields.clone();
        let name = fields.remove("name");
        fields.retain(|_, v| !v.is_null());
        let mut body = json!({"type":kind, "properties":fields});
        if let Some(name) = name.filter(Value::is_string) {
            body["name"] = name;
        }
        self.send(Method::POST, &["spaces", space, "objects"], body, None)
            .await
    }

    /// Изменяет свойства объекта. Значение null снимает соответствующее свойство.
    ///
    /// # Errors
    /// Сервер отклонил изменение или результат запроса неизвестен.
    pub async fn update_object(
        &self,
        space: &str,
        id: &str,
        fields: &Map<String, Value>,
    ) -> Result<(), WriteError> {
        let mut set = Map::new();
        let mut unset = Vec::new();
        for (key, value) in fields {
            if value.is_null() {
                unset.push(key);
            } else {
                set.insert(key.clone(), value.clone());
            }
        }
        let body = json!({"ops":[{"op":"set_properties", "set":set, "unset":unset}]});
        self.send(
            Method::PATCH,
            &["spaces", space, "objects", id],
            body,
            Some(id),
        )
        .await
        .map(|_| ())
    }

    async fn send(
        &self,
        method: Method,
        path: &[&str],
        body: Value,
        existing: Option<&str>,
    ) -> Result<String, WriteError> {
        let response = match self.request(method.clone(), path, &[], Some(&body)).await {
            Ok(response) => response,
            Err(error) => {
                let reason = error.to_string();
                return Err(WriteError::Unknown(Some(json!({
                    "method": method.as_str(), "endpoint": format!("/v2/{}", path.join("/")),
                    "request": body, "reason": reason,
                }))));
            }
        };
        let status = response.status();
        if status.is_success()
            && let Some(id) = existing
        {
            return Ok(id.to_owned());
        }
        let response = response.text().await;
        if status.is_success()
            && let Ok(text) = &response
            && let Ok(created) = serde_json::from_str::<Created>(text)
            && !created.id.is_empty()
        {
            return Ok(created.id);
        }
        let reason = match &response {
            Err(error) => error.to_string(),
            Ok(_) if status.is_success() => "В ответе Anytype нет ID созданного объекта".to_owned(),
            Ok(_) => status
                .canonical_reason()
                .unwrap_or("Ответ Anytype")
                .to_owned(),
        };
        let response = response.ok().map(|text| {
            const MAX_RESPONSE_CHARS: usize = 8192;
            let mut chars = text.chars();
            let mut excerpt: String = chars.by_ref().take(MAX_RESPONSE_CHARS).collect();
            if chars.next().is_some() {
                excerpt.push_str("\n[…]");
            }
            excerpt
        });
        let diagnostic = json!({
            "method": method.as_str(), "endpoint": format!("/v2/{}", path.join("/")),
            "status": status.as_u16(), "request": body, "response": response, "reason": reason,
        });
        if status.is_client_error() && !matches!(status.as_u16(), 408 | 429) {
            Err(WriteError::Rejected(Some(diagnostic)))
        } else {
            Err(WriteError::Unknown(Some(diagnostic)))
        }
    }

    /// Архивирует объект. При повторном запросе проверяет его состояние.
    ///
    /// # Errors
    /// Сервер отказал в архивации или результат не подтверждён.
    pub async fn archive_object(&self, space: &str, id: &str) -> Result<(), WriteError> {
        let response = self
            .request(Method::DELETE, &["spaces", space, "objects", id], &[], None)
            .await;
        match response {
            Ok(response) if response.status().is_success() => Ok(()),
            Ok(response) if matches!(response.status().as_u16(), 409 | 410) => {
                if matches!(self.explicitly_deleted(space, id).await, Ok(true)) {
                    Ok(())
                } else {
                    Err(WriteError::Rejected(None))
                }
            }
            Ok(response)
                if response.status().is_client_error()
                    && !matches!(response.status().as_u16(), 408 | 429) =>
            {
                Err(WriteError::Rejected(None))
            }
            _ => Err(WriteError::Unknown(None)),
        }
    }
}
