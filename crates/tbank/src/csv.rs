//! Выгрузка операций с колонками «Имя счёта» и «Сумма в валюте счёта».

use std::{borrow::Cow, fs, path::Path};

use ::csv::{ReaderBuilder, StringRecord, Trim};
use chrono::{NaiveDate, NaiveDateTime};
use encoding_rs::WINDOWS_1251;

use crate::{Money, Operation, OperationKind};

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("Не удалось прочитать файл CSV: {0}")]
    Read(#[from] std::io::Error),
    #[error("Неизвестная кодировка CSV")]
    Encoding,
    #[error("Не удалось разобрать CSV: {0}")]
    Csv(#[from] ::csv::Error),
    #[error("В CSV отсутствует колонка «{0}»")]
    MissingColumn(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParseReport<T> {
    pub parsed: Vec<T>,
    pub unparsed: Vec<RowError>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RowError {
    /// Номер первой физической строки записи, начиная с единицы.
    pub line: usize,
    /// Исходный текст записи после декодирования, без завершающего перевода строки.
    pub raw: String,
    pub reason: String,
}

/// Читает операции независимо от статуса. Порядок и повторы сохраняются.
/// Неразобранные записи возвращаются отдельно, с исходным текстом и причиной.
///
/// # Errors
/// Возвращает ошибку при невозможности прочитать файл или разобрать заголовок.
pub fn parse(path: impl AsRef<Path>) -> Result<ParseReport<Operation>, FileError> {
    parse_bytes(&fs::read(path)?)
}

#[cfg(test)]
mod tests;

fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, FileError> {
    Ok(match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text.trim_start_matches('\u{feff}')),
        Err(_) => WINDOWS_1251
            .decode_without_bom_handling_and_without_replacement(bytes)
            .ok_or(FileError::Encoding)?,
    })
}

fn parse_bytes(bytes: &[u8]) -> Result<ParseReport<Operation>, FileError> {
    parse_text(&decode(bytes)?)
}

/// Разбирает уже декодированную выгрузку так же, как [`parse`].
///
/// # Errors
/// Ошибка разбора заголовка или структуры CSV.
pub fn parse_text(text: &str) -> Result<ParseReport<Operation>, FileError> {
    let mut reader = ReaderBuilder::new()
        .delimiter(b';')
        .flexible(true)
        .trim(Trim::All)
        .from_reader(text.as_bytes());
    let headers = reader.headers()?;
    let width = headers.len();
    let find = |name| headers.iter().position(|h| h == name);
    let required = |name| find(name).ok_or(FileError::MissingColumn(name));
    let account = find("Имя счёта")
        .or_else(|| find("РИмя счёта"))
        .ok_or(FileError::MissingColumn("Имя счёта"))?;
    let date = required("Дата операции")?;
    let status = required("Статус")?;
    let amount = required("Сумма в валюте счёта")?;
    let currency = required("Валюта счёта")?;
    let original = find("Сумма операции");
    let original_currency = find("Валюта операции");
    let description = find("Описание");
    let category = find("Категория по-умолчанию");
    let user_category = find("Ваша категория");
    let mcc = find("MCC");
    let card = find("Номер карты");

    let message = find("Сообщение");
    let rounding = find("Округление");
    let rounded = find("Сумма операции с округлением");
    let bonuses = find("Бонусы (включая кэшбэк)");
    let analytics = find("Учёт в аналитике");
    let parse_row = |row: &StringRecord| -> Result<Operation, String> {
        if row.len() != width {
            return Err(format!("Ожидалось полей: {width}, получено: {}", row.len()));
        }
        let invalid = |column: &str| format!("Некорректное поле «{column}»");
        if row[account].is_empty() {
            return Err(invalid("Имя счёта"));
        }
        if row[status].is_empty() {
            return Err(invalid("Статус"));
        }
        let (time, time_precision) =
            parse_time(&row[date]).ok_or_else(|| invalid("Дата операции"))?;
        let amount =
            money(&row[amount], &row[currency]).ok_or_else(|| invalid("Сумма в валюте счёта"))?;
        let original_amount = field(row, original)
            .map(|s| {
                money(s, field(row, original_currency).unwrap_or(""))
                    .ok_or_else(|| invalid("Сумма операции"))
            })
            .transpose()?;
        let description = squash(field(row, description).unwrap_or(""));
        let bank_category = field(row, category).map(squash);
        Ok(Operation {
            message: field(row, message).map(str::to_owned),
            rounding: field(row, rounding)
                .map(|s| money(s, &amount.currency).ok_or_else(|| invalid("Округление")))
                .transpose()?,
            rounded_amount: field(row, rounded)
                .map(|s| {
                    money(s, &amount.currency)
                        .ok_or_else(|| invalid("Сумма операции с округлением"))
                })
                .transpose()?,
            bonuses: field(row, bonuses).map(str::to_owned),
            analytics: field(row, analytics)
                .map(|s| match s.to_lowercase().as_str() {
                    "да" | "true" => Ok(true),
                    "нет" | "false" => Ok(false),
                    _ => Err(invalid("Учёт в аналитике")),
                })
                .transpose()?,
            status: row[status].to_owned(),
            account: row[account].to_owned(),
            time,
            time_precision,
            amount,
            original_amount,
            kind: classify(bank_category.as_deref().unwrap_or(""), &description),
            description,
            bank_category,
            user_category: field(row, user_category).map(squash),
            mcc: field(row, mcc)
                .filter(|s| !s.bytes().all(|b| b == b'0'))
                .map(str::to_owned),
            card: field(row, card).map(str::to_owned),
        })
    };

    collect_rows(reader, text, parse_row)
}

fn collect_rows(
    mut reader: ::csv::Reader<&[u8]>,
    text: &str,
    parse_row: impl Fn(&StringRecord) -> Result<Operation, String>,
) -> Result<ParseReport<Operation>, FileError> {
    let mut report = ParseReport {
        parsed: Vec::new(),
        unparsed: Vec::new(),
    };
    let mut row = StringRecord::new();
    let mut last_error_start = 0;
    let mut line = 1;
    loop {
        let start =
            usize::try_from(reader.position().byte()).expect("позиция внутри строки в памяти");
        if !reader.read_record(&mut row)? {
            break;
        }
        match parse_row(&row) {
            Ok(operation) => report.parsed.push(operation),
            Err(reason) => {
                let end = usize::try_from(reader.position().byte())
                    .expect("позиция внутри строки в памяти");
                let record = &text[start..end];
                // CSV пропускает пустые строки и может оставить LF предыдущего CRLF.
                let raw = record.trim_start_matches(['\r', '\n']);
                let start = end - raw.len();
                let preceding = &text[last_error_start..start];
                line += preceding.bytes().filter(|b| *b == b'\n').count()
                    + preceding.matches('\r').count()
                    - preceding.matches("\r\n").count();
                last_error_start = start;
                report.unparsed.push(RowError {
                    line,
                    raw: raw.trim_end_matches(['\r', '\n']).to_owned(),
                    reason,
                });
            }
        }
    }
    Ok(report)
}

fn field(row: &StringRecord, column: Option<usize>) -> Option<&str> {
    column.and_then(|i| row.get(i)).filter(|s| !s.is_empty())
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimePrecision {
    Day,
    Minute,
    Second,
}

fn parse_time(s: &str) -> Option<(NaiveDateTime, TimePrecision)> {
    if let Ok(t) = NaiveDateTime::parse_from_str(s, "%d.%m.%Y %H:%M:%S") {
        return Some((t, TimePrecision::Second));
    }
    if let Ok(t) = NaiveDateTime::parse_from_str(s, "%d.%m.%Y %H:%M") {
        return Some((t, TimePrecision::Minute));
    }
    let date = NaiveDate::parse_from_str(s, "%d.%m.%Y").ok()?;
    Some((date.and_hms_opt(0, 0, 0)?, TimePrecision::Day))
}

pub(crate) fn money(value: &str, currency: &str) -> Option<Money> {
    let minor = minor_units(&value.split_whitespace().collect::<String>())?;
    let currency = match currency {
        "" | "₽" => "RUB",
        code => code,
    };
    Some(Money {
        minor,
        currency: currency.to_owned(),
    })
}

pub(crate) fn minor_units(compact: &str) -> Option<i64> {
    let (whole, fraction) = compact.split_once([',', '.']).unwrap_or((compact, ""));
    let digits = whole.strip_prefix(['+', '-']).unwrap_or(whole);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 2 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    format!("{whole}{fraction:0<2}").parse().ok()
}

pub(crate) fn classify(category: &str, description: &str) -> OperationKind {
    let description = description.to_lowercase();
    if category == "Наличные" || description.contains("банкомат") {
        return OperationKind::Atm;
    }
    match category {
        "Бонусы" => OperationKind::Cashback,
        "Комиссии" | "Услуги банка" => OperationKind::Fee,
        "Переводы"
            if [
                "между свои",
                "перевод между счетами",
                "закрытия накопительного",
                "себе из другого банка",
            ]
            .iter()
            .any(|key| description.contains(key)) =>
        {
            OperationKind::OwnTransfer
        }
        "Переводы" | "Пополнения" => OperationKind::Transfer,
        _ => OperationKind::Card,
    }
}
