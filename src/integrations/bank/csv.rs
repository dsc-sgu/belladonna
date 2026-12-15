use super::ofx::signed_bank_amount;
use crate::{Error, Result};
use csv::StringRecord;
use serde_json::{Map, Value};

#[derive(Eq, PartialEq, Hash)]
pub(crate) struct EntryKey {
    pub(crate) date: String,
    pub(crate) posted_at_local: Option<String>,
    pub(crate) currency: &'static str,
    pub(crate) signed_amount_minor: i64,
}

pub(crate) struct Supplement {
    pub(crate) key: EntryKey,
    pub(crate) mcc: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) user_category: Option<String>,
    pub(crate) raw: Map<String, Value>,
}

const INVALID_CSV: Error = Error::Invalid("Некорректный формат банковского CSV");

struct Columns {
    exact_time: bool,
    date: usize,
    status: usize,
    amount: usize,
    currency: usize,
    mcc: Option<usize>,
    category: Option<usize>,
    user_category: Option<usize>,
}

impl Columns {
    fn from_headers(headers: &StringRecord) -> Result<Self> {
        let find = |key| headers.iter().position(|name| name == key);
        let required = |key| {
            find(key).ok_or(Error::Invalid(
                "В CSV отсутствуют реквизиты даты, статуса, суммы или валюты платежа",
            ))
        };
        let exact_time = find("Сумма в валюте счёта").is_some();
        let (date, amount, currency, category) = if exact_time {
            (
                "Дата операции",
                "Сумма в валюте счёта",
                "Валюта счёта",
                "Категория по-умолчанию",
            )
        } else {
            (
                "Дата платежа",
                "Сумма платежа",
                "Валюта платежа",
                "Категория",
            )
        };
        Ok(Self {
            exact_time,
            date: required(date)?,
            status: required("Статус")?,
            amount: required(amount)?,
            currency: required(currency)?,
            mcc: find("MCC"),
            category: find(category),
            user_category: find("Ваша категория"),
        })
    }

    fn key(&self, row: &StringRecord) -> Result<EntryKey> {
        let date = row.get(self.date).ok_or(INVALID_CSV)?;
        let invalid = Error::Invalid("Некорректная дата операции в CSV");
        let (date, posted_at_local) = if self.exact_time {
            let time = time::PrimitiveDateTime::parse(
                date,
                time::macros::format_description!("[day].[month].[year] [hour]:[minute]:[second]"),
            )
            .map_err(|_| Error::Invalid("Некорректное время операции в CSV"))?;
            let local = time
                .format(time::macros::format_description!(
                    "[year]-[month]-[day]T[hour]:[minute]:[second]"
                ))
                .map_err(|_| Error::Invalid("Некорректное время операции в CSV"))?;
            (time.date(), Some(local))
        } else {
            let date = date.get(..10).ok_or(invalid)?;
            (
                time::Date::parse(
                    date,
                    time::macros::format_description!("[day].[month].[year]"),
                )
                .map_err(|_| Error::Invalid("Некорректная дата операции в CSV"))?,
                None,
            )
        };
        let amount = row.get(self.amount).ok_or(INVALID_CSV)?;
        let amount = amount.replace(char::is_whitespace, "").replace(',', ".");
        Ok(EntryKey {
            date: date.to_string(),
            posted_at_local,
            currency: "RUB",
            signed_amount_minor: signed_bank_amount(&amount)?,
        })
    }
}

pub(crate) fn parse(text: &str) -> Result<Vec<Supplement>> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b';')
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());
    let headers = reader.headers().map_err(|_| INVALID_CSV)?.clone();
    let columns = Columns::from_headers(&headers)?;
    let mut entries = Vec::new();
    for row in reader.records() {
        let row = row.map_err(|_| INVALID_CSV)?;
        if !matches!(row.get(columns.status), Some("OK" | "Ок"))
            || !matches!(row.get(columns.currency), Some("RUB" | "₽"))
        {
            continue;
        }
        let optional = |index: Option<usize>| {
            index
                .and_then(|index| row.get(index))
                .filter(|value| !value.is_empty())
        };
        let category = optional(columns.category).map(str::to_owned);
        let mcc = optional(columns.mcc)
            .filter(|value| value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_digit()))
            .map(str::to_owned);
        let raw = headers
            .iter()
            .zip(row.iter())
            .map(|(key, value)| (key.to_owned(), Value::String(value.to_owned())))
            .collect();
        entries.push(Supplement {
            key: columns.key(&row)?,
            mcc,
            category,
            user_category: optional(columns.user_category).map(str::to_owned),
            raw,
        });
    }
    Ok(entries)
}
