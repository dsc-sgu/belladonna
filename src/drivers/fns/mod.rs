mod evidence;
pub(crate) use evidence::document_fields;
pub(crate) mod http;

use crate::domain::{
    FiscalIdentity, FiscalOperation, MoneyCents, Receipt, ReceiptItem, Seller, StoreLocation,
};
use crate::{Error, Result};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Number, Value, value::RawValue};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Archive {
    version: u32,
    pub(crate) account_id: Option<String>,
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

#[derive(Deserialize)]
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
struct Item {
    name: Option<String>,
    #[serde(deserialize_with = "amount")]
    sum: i64,
    quantity: Option<Value>,
    #[serde(default, deserialize_with = "optional_amount")]
    price: Option<i64>,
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
        return MoneyCents::rubles(&text)
            .map(MoneyCents::get)
            .map_err(|_| E::custom("ожидалась сумма в рублях с точностью до копейки"));
    }
    text.parse()
        .map_err(|_| E::custom("ожидалась сумма в целых копейках"))
}

impl Detail {
    fn electronic_amount(&self) -> Option<MoneyCents> {
        self.ecash_total_sum.as_ref().and_then(decimal_rubles)
    }
}

fn decimal_rubles(value: &Value) -> Option<MoneyCents> {
    let text = match value {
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
        MoneyCents::rubles(text).ok()
    } else {
        None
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

pub(crate) struct IncomingReceipt<'a> {
    pub(crate) electronic_amount: Option<MoneyCents>,
    pub(crate) receipt: Receipt,
    pub(crate) header: &'a RawValue,
    pub(crate) detail: Option<&'a RawValue>,
}

impl Archive {
    pub(crate) fn from_page(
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

    pub(crate) fn metadata(&self) -> impl Iterator<Item = (&'static str, &str, &RawValue)> {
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

    pub(crate) fn receipt_key(raw: &RawValue) -> Result<String> {
        let key: ReceiptKey = decode(raw, "ключ чека")?;
        key.key
            .map(ProviderReceiptKey::into_string)
            .filter(|key| !key.is_empty())
            .ok_or(Error::Invalid("ФНС вернула чек без ключа"))
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        let archive: Self = serde_json::from_str(text)?;
        if archive.version != 1 {
            return Err(Error::Invalid("Поддерживается версия архива ФНС 1"));
        }
        Ok(archive)
    }

    pub(crate) fn receipts(&self) -> impl Iterator<Item = Result<IncomingReceipt<'_>>> {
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
            let operation = match detail.as_ref().and_then(|value| value.operation_type) {
                Some(1) => Some(FiscalOperation::Sale),
                Some(2) => Some(FiscalOperation::SaleReturn),
                Some(3) => Some(FiscalOperation::Expense),
                Some(4) => Some(FiscalOperation::ExpenseReturn),
                _ => None,
            };
            let reported_total = detail
                .as_ref()
                .and_then(|value| value.total_sum)
                .map_or_else(
                    || MoneyCents::rubles(&header.total_sum),
                    MoneyCents::nonnegative,
                )?;
            let date_text = detail
                .as_ref()
                .and_then(|value| value.date_time.as_deref())
                .unwrap_or(&header.created_date);
            let occurred_at = parse_date_time(date_text)?;
            let seller = Seller {
                name: detail
                    .as_ref()
                    .and_then(|value| value.user.clone())
                    .or(header.kkt_owner),
                inn: detail
                    .as_ref()
                    .and_then(|value| value.user_inn.clone())
                    .or(header.kkt_owner_inn),
            };
            let store = detail.as_ref().and_then(|value| {
                let address = value.retail_place_address.as_deref()?.trim();
                if address.is_empty() {
                    return None;
                }
                let name = value
                    .retail_place
                    .as_deref()
                    .filter(|name| !name.trim().is_empty())
                    .or(seller.name.as_deref())
                    .unwrap_or(address);
                Some(StoreLocation {
                    name: name.to_owned(),
                    address: address.to_owned(),
                })
            });
            let identity = detail.as_ref().map_or_else(
                || header.fiscal.identity(&header.fiscal),
                |value| value.fiscal.identity(&header.fiscal),
            );
            let electronic_amount = detail.as_ref().and_then(Detail::electronic_amount);
            let items = detail
                .and_then(|value| value.items)
                .map(|items| {
                    items
                        .into_iter()
                        .map(|item| {
                            Ok(ReceiptItem {
                                title: item
                                    .name
                                    .filter(|name| !name.trim().is_empty())
                                    .unwrap_or_else(|| "Позиция без названия".into()),
                                amount: MoneyCents::nonnegative(item.sum)?,
                                quantity: item.quantity.map(quantity_decimal).transpose()?,
                                price: item.price.map(MoneyCents::nonnegative).transpose()?,
                            })
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?;
            Ok(IncomingReceipt {
                electronic_amount,
                receipt: Receipt {
                    key: key.clone(),
                    identity,
                    occurred_at,
                    seller,
                    store,
                    reported_total,
                    detail: items,
                    operation,
                },
                header: raw,
                detail: raw_detail,
            })
        })
    }
}

fn decode<T: serde::de::DeserializeOwned>(raw: &RawValue, record: &'static str) -> Result<T> {
    serde_json::from_str(raw.get()).map_err(|source| Error::FnsPayload {
        record,
        source: Some(source),
    })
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

fn quantity_decimal(value: Value) -> Result<String> {
    let invalid = Error::Invalid("Некорректное количество в позиции чека");
    let text = match value {
        Value::String(value) => value,
        Value::Number(value) => value.to_string(),
        _ => return Err(invalid),
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(invalid);
    }
    Ok(text)
}

pub(crate) fn account_id(token: &str) -> Result<String> {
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
