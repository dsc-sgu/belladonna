//! Справка о движении и кредитная выписка. Баллы не входят в денежные обороты.
use crate::{Money, csv::RowError};
use chrono::{NaiveDate, NaiveTime};
use std::path::Path;
macro_rules! re {
    ($p:literal) => {{
        static R: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new($p).unwrap());
        &*R
    }};
}
mod header;
mod matching;
mod rows;
pub use matching::{CsvMatch, match_csv};

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("Не удалось прочитать PDF: {0}")]
    Pdf(#[from] statement_pdf::Error),
    #[error("Некорректная выписка: {0}")]
    Invalid(&'static str),
}
#[derive(Debug)]
pub struct Report {
    pub document: Document,
    pub incoming_minor: i64,
    pub outgoing_minor: i64,
    pub parsed: Vec<Entry>,
    pub unparsed: Vec<RowError>,
}
#[derive(Debug)]
pub enum Document {
    Movement(Movement),
    Credit(Credit),
}
#[derive(Debug)]
pub struct Movement {
    pub number: String,
    pub issued_on: NaiveDate,
    pub account: String,
    pub contract: String,
    pub contract_date: NaiveDate,
    pub period: (NaiveDate, NaiveDate),
}
#[derive(Debug)]
pub struct Credit {
    pub contract: String,
    pub issued_on: NaiveDate,
    pub due_on: NaiveDate,
    pub minimum_payment_minor: i64,
    pub limit_minor: i64,
    pub opening: (NaiveDate, i64),
    pub closing: (NaiveDate, i64),
    pub points: Points,
}
/// Сотые доли бонусного балла, не копейки.
#[derive(Debug)]
pub struct Points {
    pub opening: i64,
    pub earned: i64,
    pub spent: i64,
    pub closing: i64,
}
#[derive(Debug)]
pub struct Entry {
    pub date: NaiveDate,
    pub time: Option<NaiveTime>,
    pub posted_on: NaiveDate,
    pub posted_time: Option<NaiveTime>,
    pub amount: Money,
    pub original: Money,
    pub description: String,
    pub card: Option<String>,
    pub raw: String,
}
impl Report {
    /// Сверка рублёвых оборотов; у кредитной выписки также проверяется денежный баланс.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        let (mut plus, mut minus) = (0_i128, 0_i128);
        for row in &self.parsed {
            if row.amount.currency != "RUB" {
                return false;
            }
            let a = i128::from(row.amount.minor);
            plus += a.max(0);
            minus -= a.min(0);
        }
        self.unparsed.is_empty()
            && (plus, minus) == (self.incoming_minor.into(), self.outgoing_minor.into())
            && match &self.document {
                Document::Credit(c) => i128::from(c.opening.1) + plus - minus == c.closing.1.into(),
                Document::Movement(_) => true,
            }
    }
}
/// # Errors
/// Неизвестный документ, ошибка чтения PDF или неполная шапка выписки.
pub fn parse(path: impl AsRef<Path>) -> Result<Report, FileError> {
    parse_text(&statement_pdf::read_text(path)?)
}
fn parse_text(text: &str) -> Result<Report, FileError> {
    let (document, incoming_minor, outgoing_minor) = header::parse(text)?;
    let (parsed, unparsed) = rows::parse(text, matches!(&document, Document::Credit(_)))?;
    Ok(Report {
        document,
        incoming_minor,
        outgoing_minor,
        parsed,
        unparsed,
    })
}
fn date(s: &str) -> Option<NaiveDate> {
    let fmt = if s.len() == 8 { "%d.%m.%y" } else { "%d.%m.%Y" };
    NaiveDate::parse_from_str(s, fmt).ok()
}
fn money(s: &str) -> Option<Money> {
    let s = s.trim();
    let cut = s.rfind(|c: char| c.is_ascii_digit())? + 1;
    let currency = match s[cut..].trim() {
        "₽" | "RUB" => "RUB",
        "$" | "USD" => "USD",
        "€" | "EUR" => "EUR",
        "CNY" => "CNY",
        _ => return None,
    };
    crate::csv::money(&s[..cut], currency)
}

#[cfg(test)]
mod tests;
