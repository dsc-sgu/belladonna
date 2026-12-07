use super::Application;
#[cfg(feature = "anytype")]
use crate::drivers::anytype::AnytypeClient;
use crate::{Error, Result};
#[cfg(feature = "anytype")]
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
#[cfg(feature = "anytype")]
use std::collections::BTreeSet;
use std::sync::Arc;

#[async_trait::async_trait]
pub trait SecretStore: Send + Sync {
    async fn put(&self, value: &str) -> Result<String>;
    async fn get(&self, reference: &str) -> Result<String>;
    async fn find(&self, reference: &str) -> Result<Option<String>> {
        self.get(reference).await.map(Some)
    }
    async fn remove(&self, reference: &str) -> Result<()>;
}

#[cfg(feature = "anytype")]
#[derive(Clone, Copy)]
pub enum AnytypeCredential<'a> {
    Input(&'a str),
    Saved(&'a str),
}

#[cfg(feature = "anytype")]
#[derive(Clone, Serialize, Deserialize)]
pub struct AnytypeDraft {
    pub id: Option<String>,
    pub expected_revision: Option<i64>,
    pub name: String,
    pub base_url: String,
    pub space_id: String,
    pub read: bool,
    pub write: bool,
    pub mappings: Vec<AnytypeMapping>,
}

#[cfg(feature = "anytype")]
#[derive(Clone, Serialize, Deserialize)]
pub struct AnytypeMapping {
    pub local_type: String,
    pub external_type: String,
    pub fields: Vec<AnytypeFieldMapping>,
}

#[cfg(feature = "anytype")]
#[derive(Clone, Serialize, Deserialize)]
pub struct AnytypeFieldMapping {
    pub local_field: String,
    pub external_field: String,
    pub direction: FieldDirection,
    #[serde(default)]
    pub conversion: Option<String>,
}

#[cfg(feature = "anytype")]
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldDirection {
    Import,
    Export,
    Both,
}

#[cfg(feature = "anytype")]
impl FieldDirection {
    pub(crate) fn imports(self) -> bool {
        matches!(self, Self::Import | Self::Both)
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Export => "export",
            Self::Both => "both",
        }
    }
}

#[cfg(feature = "anytype")]
#[derive(Deserialize, Serialize)]
pub struct AnytypeSpace {
    pub id: String,
    pub name: String,
    pub icon: Option<Value>,
}

#[cfg(feature = "anytype")]
#[derive(Deserialize, Serialize)]
pub struct AnytypeType {
    pub key: String,
    pub name: String,
    pub icon: Option<Value>,
}

#[cfg(feature = "anytype")]
#[derive(Deserialize, Serialize)]
pub struct AnytypeField {
    #[serde(rename(deserialize = "property"))]
    pub key: String,
    pub name: String,
    pub format: String,
}

#[derive(Serialize)]
pub struct SavedConnection {
    pub connection_id: String,
    pub config_revision: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ConnectionSettings {
    pub connection_id: String,
    pub name: String,
    pub provider_key: String,
    pub config_revision: i64,
    pub read: bool,
    pub write: bool,
    pub has_secret: bool,
    pub settings: sqlx::types::Json<Value>,
}

#[derive(Serialize)]
pub struct ProviderDescription {
    pub key: &'static str,
    pub name: &'static str,
    pub can_read: bool,
    pub can_write: bool,
}

impl Application {
    #[must_use]
    pub fn with_secret_store(mut self, secrets: Arc<dyn SecretStore>) -> Self {
        self.secrets = secrets;
        self
    }

    #[must_use]
    pub fn list_providers(&self) -> Vec<ProviderDescription> {
        vec![
            ProviderDescription {
                key: "fns",
                name: "Мои чеки онлайн",
                can_read: true,
                can_write: false,
            },
            #[cfg(feature = "anytype")]
            ProviderDescription {
                key: "anytype",
                name: "Anytype",
                can_read: true,
                can_write: true,
            },
            ProviderDescription {
                key: "ofx",
                name: "Банковская выписка OFX",
                can_read: true,
                can_write: false,
            },
            ProviderDescription {
                key: "json",
                name: "JSON",
                can_read: false,
                can_write: true,
            },
        ]
    }

    /// Reads settings and whether a secret is configured.
    ///
    /// # Errors
    /// Returns an error if the connection is absent or storage cannot be read.
    pub async fn get_connection_settings(&self, id: &str) -> Result<ConnectionSettings> {
        self.store.connection_settings(id).await
    }

    /// Removes a connection from the active list, preserving exchange history.
    ///
    /// # Errors
    /// Returns an error if the connection is absent or cannot be saved.
    pub async fn remove_connection(&self, id: &str) -> Result<()> {
        self.store.remove_connection(id).await
    }

    /// Edits an active local provider connection using its expected revision.
    ///
    /// # Errors
    /// Returns an error for invalid settings, a stale draft or storage failure.
    pub async fn edit_local_connection(
        &self,
        id: &str,
        name: &str,
        phone: Option<&str>,
        output: Option<&str>,
        revision: i64,
    ) -> Result<i64> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("Укажите название подключения"));
        }
        let current = self.get_connection_settings(id).await?;
        let mut settings = current.settings.0;
        match current.provider_key.as_str() {
            "fns" => {
                if let Some(phone) = phone {
                    settings["phone"] = super::fns::normalize_phone(phone)?.into();
                }
            }
            "json" => {
                if let Some(output) = output {
                    let path = self.json_output_path(std::path::Path::new(output)).await?;
                    settings["output"] = path
                        .to_str()
                        .ok_or(Error::Invalid("Путь к файлу должен быть в UTF-8"))?
                        .into();
                }
            }
            "ofx" => {
                if let Some(input) = output {
                    settings["ofx_path"] =
                        super::bank::normalize_ofx_path(std::path::Path::new(input))?.into();
                }
            }
            _ => return Err(Error::Invalid("Выберите локальный провайдер")),
        }
        self.store
            .edit_local_connection(id, name, &current.provider_key, &settings, revision)
            .await
    }

    /// Requests the spaces available to the supplied credential.
    ///
    /// # Errors
    /// Returns an error if credentials, storage or the provider cannot be accessed.
    #[cfg(feature = "anytype")]
    pub async fn inspect_anytype(
        &self,
        base: &str,
        credential: AnytypeCredential<'_>,
    ) -> Result<Vec<AnytypeSpace>> {
        self.anytype_client(base, credential).await?.spaces().await
    }

    /// Reads type metadata for the chosen space.
    ///
    /// # Errors
    /// Returns an error if credentials, storage or the provider cannot be accessed.
    #[cfg(feature = "anytype")]
    pub async fn list_anytype_types(
        &self,
        base: &str,
        credential: AnytypeCredential<'_>,
        space: &str,
    ) -> Result<Vec<AnytypeType>> {
        self.anytype_client(base, credential)
            .await?
            .types(space)
            .await
    }

    /// Reads the fields of the chosen type.
    ///
    /// # Errors
    /// Returns an error if credentials, storage or the provider cannot be accessed.
    #[cfg(feature = "anytype")]
    pub async fn list_anytype_fields(
        &self,
        base: &str,
        credential: AnytypeCredential<'_>,
        space: &str,
        key: &str,
    ) -> Result<Vec<AnytypeField>> {
        self.anytype_client(base, credential)
            .await?
            .fields(space, key)
            .await
    }

    /// Validates and stores an Anytype connection, including partial or empty mappings.
    ///
    /// # Errors
    /// Returns an error for invalid settings, an expired draft, a provider failure or a storage error.
    #[cfg(feature = "anytype")]
    pub async fn save_anytype(
        &self,
        draft: &AnytypeDraft,
        credential: AnytypeCredential<'_>,
    ) -> Result<SavedConnection> {
        validate_draft(draft)?;
        let base = AnytypeClient::base_url(&draft.base_url)?;
        let client = self.anytype_client(base.as_str(), credential).await?;
        if !client
            .spaces()
            .await?
            .iter()
            .any(|space| space.id == draft.space_id)
        {
            return Err(Error::Invalid("Выбранное пространство Anytype недоступно"));
        }
        for mapping in &draft.mappings {
            let fields = client
                .fields(&draft.space_id, &mapping.external_type)
                .await?;
            if mapping.fields.iter().any(|mapping| {
                !fields
                    .iter()
                    .any(|field| field.key == mapping.external_field)
            }) {
                return Err(Error::Invalid("Внешнее поле Anytype недоступно"));
            }
        }
        let reference = match credential {
            AnytypeCredential::Input(token) => self.secrets.put(token).await?,
            AnytypeCredential::Saved(id) if draft.id.as_deref() == Some(id) => {
                self.store.anytype_credential(id).await?.1
            }
            AnytypeCredential::Saved(_) => {
                return Err(Error::Invalid(
                    "Сохранённый секрет принадлежит другому подключению",
                ));
            }
        };
        let saved = self
            .store
            .save_anytype(draft, base.as_str(), &reference)
            .await;
        if saved.is_err() && matches!(credential, AnytypeCredential::Input(_)) {
            self.secrets.remove(&reference).await?;
        }
        saved
    }

    #[cfg(feature = "anytype")]
    async fn anytype_client(
        &self,
        base: &str,
        credential: AnytypeCredential<'_>,
    ) -> Result<AnytypeClient> {
        let token = match credential {
            AnytypeCredential::Input(token) if !token.trim().is_empty() => token.to_owned(),
            AnytypeCredential::Input(_) => return Err(Error::Invalid("Укажите токен Anytype")),
            AnytypeCredential::Saved(id) => {
                let (saved_base, reference) = self.store.anytype_credential(id).await?;
                if saved_base != AnytypeClient::base_url(base)?.as_str() {
                    return Err(Error::Invalid("Для другого адреса API нужен новый токен"));
                }
                self.secrets.get(&reference).await?
            }
        };
        AnytypeClient::new(base, token)
    }
}

#[cfg(feature = "anytype")]
pub(crate) fn is_ledger_anytype_type(kind: &str) -> bool {
    matches!(kind, "ledger_account" | "ledger_transaction" | "posting")
}

#[cfg(feature = "anytype")]
fn validate_draft(draft: &AnytypeDraft) -> Result<()> {
    if draft.name.trim().is_empty()
        || draft.space_id.trim().is_empty()
        || !(draft.read || draft.write)
    {
        return Err(Error::Invalid(
            "Укажите название, пространство и направления Anytype",
        ));
    }
    if draft.id.is_some() != draft.expected_revision.is_some() {
        return Err(Error::Invalid(
            "Укажите текущую версию редактируемого подключения",
        ));
    }
    let mut local = BTreeSet::new();
    let mut external = BTreeSet::new();
    for mapping in &draft.mappings {
        if !matches!(
            mapping.local_type.as_str(),
            "receipt" | "expense" | "store" | "counterparty" | "expense_category"
        ) && !is_ledger_anytype_type(&mapping.local_type)
            || mapping.external_type.is_empty()
            || !local.insert(&mapping.local_type)
            || !external.insert(&mapping.external_type)
        {
            return Err(Error::Invalid(
                "Сопоставление типов Anytype должно быть однозначным",
            ));
        }
        let mut fields = BTreeSet::new();
        let mut external_fields = BTreeSet::new();
        for field in &mapping.fields {
            if field.local_field.is_empty()
                || field.external_field.is_empty()
                || !fields.insert(&field.local_field)
                || (is_ledger_anytype_type(&mapping.local_type)
                    && !external_fields.insert(&field.external_field))
                || (is_ledger_anytype_type(&mapping.local_type)
                    && field.direction.imports()
                    && (mapping.local_type != "ledger_transaction"
                        || field.local_field != "description"))
                || (matches!(
                    field.direction,
                    FieldDirection::Import | FieldDirection::Both
                ) && !draft.read)
                || (matches!(
                    field.direction,
                    FieldDirection::Export | FieldDirection::Both
                ) && !draft.write)
            {
                return Err(Error::Invalid("Недопустимое сопоставление поля Anytype"));
            }
        }
    }
    Ok(())
}
