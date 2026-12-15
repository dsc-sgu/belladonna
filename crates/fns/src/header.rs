use crate::{Error, Result};
use serde::Deserialize;
use serde_json::{Number, value::RawValue};

#[derive(Deserialize)]
#[serde(untagged)]
enum ProviderReceiptKey {
    Text(String),
    Number(Number),
}

impl ProviderReceiptKey {
    fn into_string(self) -> String {
        match self {
            Self::Text(key) => key,
            Self::Number(key) => key.to_string(),
        }
    }
}

#[derive(Deserialize)]
struct ReceiptKey {
    key: Option<ProviderReceiptKey>,
}

/// # Errors
/// В заголовке отсутствует корректный ключ чека.
pub fn receipt_key(raw: &RawValue) -> Result<String> {
    let key: ReceiptKey = decode(raw, "ключ чека")?;
    key.key
        .map(ProviderReceiptKey::into_string)
        .filter(|key| !key.is_empty())
        .ok_or(Error::Invalid("ФНС вернула чек без ключа"))
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(
    raw: &RawValue,
    record: &'static str,
) -> Result<T> {
    serde_json::from_str(raw.get()).map_err(|source| Error::Payload { record, source })
}
