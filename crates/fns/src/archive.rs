use crate::{Error, Result};
use serde::Deserialize;
use serde_json::{Number, Value, value::RawValue};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Archive {
    version: u32,
    pub account_id: Option<String>,
    receipts: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    fiscal_data: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    brands: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    receipt_page_metadata: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    notifications: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    notification_page_metadata: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    account: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    partner_images: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    unavailable: BTreeMap<String, Box<RawValue>>,
}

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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    key: Option<ProviderReceiptKey>,
    created_date: String,
    total_sum: String,
    kkt_owner: Option<String>,
    kkt_owner_inn: Option<String>,
    #[serde(flatten)]
    fiscal: FiscalFields,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Detail {
    #[serde(default, deserialize_with = "optional_amount")]
    total_sum: Option<i64>,
    ecash_total_sum: Option<Value>,
    #[serde(default, deserialize_with = "optional_integer")]
    operation_type: Option<u8>,
    date_time: Option<String>,
    user: Option<String>,
    user_inn: Option<String>,
    retail_place: Option<String>,
    retail_place_address: Option<String>,
    items: Option<Vec<Item>>,
    #[serde(flatten)]
    fiscal: FiscalFields,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FiscalFields {
    #[serde(rename = "fiscalDriveNumber")]
    drive_number: Option<Value>,
    #[serde(rename = "fiscalDocumentNumber")]
    document_number: Option<Value>,
    #[serde(
        rename = "fiscalSign",
        alias = "fiscalDocumentSign",
        alias = "fiscalSignNumber"
    )]
    sign: Option<Value>,
}

fn fiscal_number(field: Option<&Value>) -> Option<String> {
    let digits = match field? {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        _ => return None,
    };
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then_some(digits)
}

impl FiscalFields {
    fn identity(&self, header: &Self) -> Option<FiscalIdentity> {
        Some(FiscalIdentity {
            drive: fiscal_number(self.drive_number.as_ref().or(header.drive_number.as_ref()))?,
            document: fiscal_number(
                self.document_number
                    .as_ref()
                    .or(header.document_number.as_ref()),
            )?,
            sign: fiscal_number(self.sign.as_ref().or(header.sign.as_ref()))?,
        })
    }
}

#[derive(Deserialize)]
pub struct Item {
    pub name: Option<String>,
    #[serde(deserialize_with = "amount")]
    pub sum: i64,
    pub quantity: Option<Value>,
    #[serde(default, deserialize_with = "optional_amount")]
    pub price: Option<i64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WireInteger<T> {
    Integer(T),
    Text(String),
}

impl<T: std::str::FromStr> WireInteger<T> {
    fn parse<E: serde::de::Error>(self) -> std::result::Result<T, E> {
        match self {
            Self::Integer(value) => Ok(value),
            Self::Text(value) => value
                .parse()
                .map_err(|_| E::custom("ожидалось целое число")),
        }
    }
}

fn amount<'de, D>(input: D) -> std::result::Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    amount_cents(Value::deserialize(input)?)
}

fn optional_amount<'de, D>(input: D) -> std::result::Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<Value>::deserialize(input)?
        .map(amount_cents)
        .transpose()
}

fn amount_cents<E: serde::de::Error>(value: Value) -> std::result::Result<i64, E> {
    let text = match value {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text,
        _ => return Err(E::custom("ожидалась денежная сумма")),
    };
    // The FNS API returns decimal rubles. Older archives and clients can supply integer kopecks.
    if text.contains('.') {
        return rubles(&text)
            .map_err(|_| E::custom("ожидалась сумма в рублях с точностью до копейки"));
    }
    text.parse()
        .map_err(|_| E::custom("ожидалась сумма в целых копейках"))
}

impl Detail {
    fn electronic_amount(&self) -> Option<i64> {
        let text = match self.ecash_total_sum.as_ref()? {
            Value::Number(number) => number.as_str(),
            Value::String(text) => text,
            _ => return None,
        };
        // Older archives can contain integer kopecks, while fiscal responses use rubles.
        if text == "0"
            || text
                .split_once('.')
                .is_some_and(|(_, fraction)| !fraction.is_empty())
        {
            rubles(text).ok()
        } else {
            None
        }
    }
}

fn optional_integer<'de, D, T>(input: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + std::str::FromStr,
{
    Option::<WireInteger<T>>::deserialize(input)?
        .map(WireInteger::parse)
        .transpose()
}

pub struct FiscalIdentity {
    pub drive: String,
    pub document: String,
    pub sign: String,
}

/// Суммы в копейках. Код операции — как в ответе сервиса, включая неизвестные коды.
pub struct Receipt<'a> {
    pub key: &'a str,
    pub identity: Option<FiscalIdentity>,
    pub occurred_at: time::PrimitiveDateTime,
    pub operation_type: Option<u8>,
    pub seller_name: Option<String>,
    pub seller_inn: Option<String>,
    pub retail_place: Option<String>,
    pub retail_place_address: Option<String>,
    pub reported_total: i64,
    pub electronic_amount: Option<i64>,
    pub items: Option<Vec<Item>>,
    pub header: &'a RawValue,
    pub detail: Option<&'a RawValue>,
}

impl Archive {
    #[must_use]
    pub fn from_page(
        receipts: BTreeMap<String, Box<RawValue>>,
        fiscal_data: BTreeMap<String, Box<RawValue>>,
    ) -> Self {
        Self {
            version: 1,
            account_id: None,
            receipts,
            fiscal_data,
            brands: BTreeMap::new(),
            receipt_page_metadata: BTreeMap::new(),
            notifications: BTreeMap::new(),
            notification_page_metadata: BTreeMap::new(),
            account: BTreeMap::new(),
            partner_images: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        }
    }

    pub fn metadata(&self) -> impl Iterator<Item = (&'static str, &str, &RawValue)> {
        [
            ("brands", &self.brands),
            ("receiptPageMetadata", &self.receipt_page_metadata),
            ("notifications", &self.notifications),
            ("notificationPageMetadata", &self.notification_page_metadata),
            ("account", &self.account),
            ("partnerImages", &self.partner_images),
            ("unavailable", &self.unavailable),
        ]
        .into_iter()
        .flat_map(|(kind, section)| {
            section
                .iter()
                .map(move |(key, value)| (kind, key.as_str(), value.as_ref()))
        })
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

    /// Читает контейнер архива. Записи проверяются по мере вызова [`Self::receipts`].
    ///
    /// # Errors
    /// Некорректный JSON или неподдерживаемая версия архива.
    pub fn parse(text: &str) -> Result<Self> {
        let archive: Self = serde_json::from_str(text)?;
        if archive.version != 1 {
            return Err(Error::Invalid("Поддерживается версия архива ФНС 1"));
        }
        Ok(archive)
    }

    pub fn receipts(&self) -> impl Iterator<Item = Result<Receipt<'_>>> {
        self.receipts.iter().map(|(key, raw)| {
            let header: Header = decode(raw, "заголовок чека")?;
            if key.is_empty()
                || header
                    .key
                    .map(ProviderReceiptKey::into_string)
                    .is_some_and(|value| &value != key)
            {
                return Err(Error::Invalid("Ключ записи не совпадает с ключом чека ФНС"));
            }
            let raw_detail = self.fiscal_data.get(key).map(Box::as_ref);
            let detail: Option<Detail> = raw_detail
                .map(|value| decode(value, "детализация чека"))
                .transpose()?;
            let electronic_amount = detail.as_ref().and_then(Detail::electronic_amount);
            let detail = detail.unwrap_or_default();
            let reported_total = detail
                .total_sum
                .map_or_else(|| rubles(&header.total_sum), Ok)?;
            let occurred_at =
                parse_date_time(detail.date_time.as_deref().unwrap_or(&header.created_date))?;
            Ok(Receipt {
                key,
                identity: detail.fiscal.identity(&header.fiscal),
                occurred_at,
                operation_type: detail.operation_type,
                reported_total,
                electronic_amount,
                seller_name: detail.user.or(header.kkt_owner),
                seller_inn: detail.user_inn.or(header.kkt_owner_inn),
                retail_place: detail.retail_place,
                retail_place_address: detail.retail_place_address,
                items: detail.items,
                header: raw,
                detail: raw_detail,
            })
        })
    }
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(
    raw: &RawValue,
    record: &'static str,
) -> Result<T> {
    serde_json::from_str(raw.get()).map_err(|source| Error::Payload { record, source })
}

fn parse_date_time(text: &str) -> Result<time::PrimitiveDateTime> {
    use time::macros::format_description;
    let format = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
    let fractional =
        format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond]");
    time::PrimitiveDateTime::parse(text, format)
        .or_else(|_| time::PrimitiveDateTime::parse(text, fractional))
        .map_err(|_| Error::Invalid("Некорректная дата расчёта ФНС"))
}

fn rubles(value: &str) -> Result<i64> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || fraction.len() > 2
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(Error::Invalid(
            "Сумма списка ФНС должна быть указана с точностью до копейки",
        ));
    }
    let fraction_cents = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<i64>().unwrap_or_default() * 10,
        _ => fraction.parse::<i64>().unwrap_or_default(),
    };
    whole
        .parse::<i64>()
        .ok()
        .and_then(|rubles| rubles.checked_mul(100))
        .and_then(|cents| cents.checked_add(fraction_cents))
        .ok_or(Error::Invalid("Переполнение суммы в копейках"))
}
