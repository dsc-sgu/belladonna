use crate::domain::MoneyCents;
use crate::{Error, Result};
use serde_json::{Map, Value};

#[derive(Eq, PartialEq, Hash)]
pub(crate) struct EntryKey {
    pub(crate) date: String,
    pub(crate) currency: &'static str,
    pub(crate) signed_amount_minor: i64,
}

pub(crate) struct Supplement {
    pub(crate) key: EntryKey,
    pub(crate) mcc: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) raw: Map<String, Value>,
}

const INVALID_CSV: Error = Error::Invalid("Некорректный формат банковского CSV");

pub(crate) fn parse(text: &str) -> Result<Vec<Supplement>> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b';')
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());
    let headers = reader.headers().map_err(|_| INVALID_CSV)?.clone();
    let required = |key| {
        headers
            .iter()
            .position(|name| name == key)
            .ok_or(Error::Invalid(
                "В CSV отсутствуют реквизиты даты, статуса, суммы или валюты платежа",
            ))
    };
    let date = required("Дата платежа")?;
    let status = required("Статус")?;
    let amount = required("Сумма платежа")?;
    let currency = required("Валюта платежа")?;
    let mcc = headers.iter().position(|field| field == "MCC");
    let category = headers.iter().position(|field| field == "Категория");
    let mut entries = Vec::new();
    for row in reader.records() {
        let row = row.map_err(|_| INVALID_CSV)?;
        if row.get(status) != Some("OK") || !matches!(row.get(currency), Some("RUB" | "₽")) {
            continue;
        }
        let date = row
            .get(date)
            .and_then(|value| value.get(..10))
            .ok_or(Error::Invalid("Некорректная дата платежа в CSV"))?;
        let date = time::Date::parse(
            date,
            time::macros::format_description!("[day].[month].[year]"),
        )
        .map_err(|_| Error::Invalid("Некорректная дата платежа в CSV"))?;
        let signed_amount_minor = amount_minor(row.get(amount).ok_or(INVALID_CSV)?)?;
        let optional = |index: Option<usize>| {
            index
                .and_then(|index| row.get(index))
                .filter(|value| !value.is_empty())
        };
        let category = optional(category).map(str::to_owned);
        let mcc = optional(mcc)
            .filter(|value| value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_digit()))
            .map(str::to_owned);
        let raw = headers
            .iter()
            .zip(row.iter())
            .map(|(key, value)| (key.to_owned(), Value::String(value.to_owned())))
            .collect();
        entries.push(Supplement {
            key: EntryKey {
                date: date.to_string(),
                currency: "RUB",
                signed_amount_minor,
            },
            mcc,
            category,
            raw,
        });
    }
    Ok(entries)
}

fn amount_minor(value: &str) -> Result<i64> {
    let value = value.replace(char::is_whitespace, "").replace(',', ".");
    let amount = value.strip_prefix(['-', '+']).unwrap_or(&value);
    let absolute = MoneyCents::rubles(amount)?.get();
    Ok(if value.starts_with('-') {
        -absolute
    } else {
        absolute
    })
}
