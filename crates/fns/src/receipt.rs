use crate::Result;
use chrono::NaiveDateTime;
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, de};
use serde_json::Number;

/// Читает JSON-массив фискальных документов «Мои чеки онлайн».
/// Денежные поля — числа в рублях, в том числе целые.
///
/// # Errors
/// Неверная структура документа, сумма, время или фискальный идентификатор.
pub fn parse(text: &str) -> Result<Vec<Receipt>> {
    Ok(serde_json::from_str(text)?)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    #[serde(deserialize_with = "digits")]
    pub fiscal_drive_number: String,
    pub fiscal_document_number: u64,
    #[serde(deserialize_with = "digits")]
    pub fiscal_sign: String,
    pub date_time: NaiveDateTime,
    pub operation_type: u8,
    #[serde(deserialize_with = "rubles")]
    pub total_sum: Decimal,
    #[serde(default, deserialize_with = "optional_rubles")]
    pub ecash_total_sum: Option<Decimal>,
    #[serde(default, deserialize_with = "optional_rubles")]
    pub cash_total_sum: Option<Decimal>,
    #[serde(default, deserialize_with = "optional_rubles")]
    pub prepaid_sum: Option<Decimal>,
    #[serde(default, deserialize_with = "optional_rubles")]
    pub credit_sum: Option<Decimal>,
    #[serde(default, deserialize_with = "optional_rubles")]
    pub provision_sum: Option<Decimal>,
    pub user: Option<String>,
    pub user_inn: Option<String>,
    pub retail_place: Option<String>,
    pub retail_place_address: Option<String>,
    pub correction_type: Option<u8>,
    pub correction_base: Option<Correction>,
    pub items: Vec<Item>,
}

impl Receipt {
    #[must_use]
    pub fn id(&self) -> String {
        format!(
            "{}:{}:{}",
            self.fiscal_drive_number, self.fiscal_document_number, self.fiscal_sign
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Correction {
    pub correction_document_date: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub name: Option<String>,
    #[serde(deserialize_with = "rubles")]
    pub sum: Decimal,
    #[serde(deserialize_with = "quantity")]
    pub quantity: Decimal,
    #[serde(deserialize_with = "rubles")]
    pub price: Decimal,
    pub unit: Option<String>,
    pub items_quantity_measure: Option<u16>,
    pub payment_type: Option<u8>,
    pub product_type: Option<u8>,
    pub provider_inn: Option<String>,
    pub provider_data: Option<Provider>,
    pub product_code_new: Option<ProductCode>,
    pub nds: Option<u8>,
    #[serde(default, deserialize_with = "optional_rubles")]
    pub nds_sum: Option<Decimal>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub provider_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ProductCode {
    pub code: Option<Code>,
}

#[derive(Debug, Deserialize)]
pub struct Code {
    pub gtin: Option<String>,
}

fn digits<'de, D: Deserializer<'de>>(input: D) -> std::result::Result<String, D::Error> {
    let value = String::deserialize(input)?;
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(de::Error::custom("ожидался фискальный номер"));
    }
    Ok(value)
}

// serde_json/arbitrary_precision сохраняет исходное число, не проходя через f64.
fn decimal<E: de::Error>(number: &Number, scale: u32) -> std::result::Result<Decimal, E> {
    let value = Decimal::from_str_exact(number.as_str())
        .map_err(E::custom)?
        .normalize();
    if value < Decimal::ZERO || value.scale() > scale {
        return Err(E::custom("недопустимая величина или точность"));
    }
    Ok(value)
}

fn rubles<'de, D: Deserializer<'de>>(input: D) -> std::result::Result<Decimal, D::Error> {
    decimal(&Number::deserialize(input)?, 2)
}

fn optional_rubles<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<Decimal>, D::Error> {
    Option::<Number>::deserialize(input)?
        .as_ref()
        .map(|n| decimal(n, 2))
        .transpose()
}

fn quantity<'de, D: Deserializer<'de>>(input: D) -> std::result::Result<Decimal, D::Error> {
    decimal(&Number::deserialize(input)?, 18)
}
