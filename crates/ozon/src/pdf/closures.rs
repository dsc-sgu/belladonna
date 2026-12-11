use super::{FileError, RowError, kopecks};
use crate::ClosedAccount;
use chrono::NaiveDate;
use regex::Regex;
use std::path::Path;

/// Читает все блоки справок о закрытии. Анкетные данные в отчёт не входят.
///
/// # Errors
/// Возвращает ошибку, если PDF недоступен или это не справка о закрытии.
pub fn parse_closures(path: impl AsRef<Path>) -> Result<ClosureReport, FileError> {
    parse_text(&statement_pdf::read_text(path)?)
}

#[derive(Debug)]
pub struct ClosureReport {
    pub parsed: Vec<ClosedAccount>,
    pub unparsed: Vec<RowError>,
}

fn parse_text(text: &str) -> Result<ClosureReport, FileError> {
    let title = "Справка о закрытии счёта";
    if !text.contains(title) {
        return Err(FileError::Invalid("вид документа"));
    }
    let mut report = ClosureReport {
        parsed: Vec::new(),
        unparsed: Vec::new(),
    };
    let sections: Vec<_> = text
        .match_indices(title)
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    for bounds in sections.windows(2) {
        let section = &text[bounds[0]..bounds[1]];
        let Some((_, fields)) = section.split_once("Основные условия и основание закрытия:")
        else {
            report.unparsed.push(RowError {
                line: text[..bounds[0]].lines().count() + 1,
                raw: title.into(),
                reason: "нет блока условий закрытия".into(),
            });
            continue;
        };
        let raw = fields
            .split_once("С уважением")
            .map_or(fields, |(body, _)| body)
            .trim();
        match account(raw) {
            Ok(a) => report.parsed.push(a),
            Err(reason) => report.unparsed.push(RowError {
                line: text[..bounds[0] + section.find(raw).unwrap_or(0)]
                    .lines()
                    .count()
                    + 1,
                raw: raw.to_owned(),
                reason: reason.into(),
            }),
        }
    }
    Ok(report)
}

fn account(raw: &str) -> Result<ClosedAccount, &'static str> {
    let field = |label| {
        raw.lines()
            .find_map(|l| l.trim().strip_prefix(label))
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or("поле справки о закрытии")
    };
    let interest = regex!(r"^([\d ,.\x{a0}]+)\s+(\S.*)$")
        .captures(field("Сумма выплаченных процентов по Счёту:")?)
        .ok_or("выплаченные проценты")?;
    Ok(ClosedAccount {
        account: field("Номер Счёта:")?.into(),
        product: field("Вид Счёта:")?.into(),
        opened_on: date(field("Дата открытия Счёта:")?)?,
        closed_on: date(field("Дата закрытия Счёта:")?)?,
        interest_paid_minor: kopecks(&interest[1])?,
        currency_label: interest[2].into(),
        reason: field("Основание закрытия Счёта:")?.into(),
    })
}
fn date(s: &str) -> Result<NaiveDate, &'static str> {
    let mut parts = s.split_whitespace();
    let bad = "дата справки";
    let day = parts.next().and_then(|s| s.parse().ok()).ok_or(bad)?;
    let word = parts.next().ok_or(bad)?;
    let month = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ]
    .iter()
    .zip(1..=12)
    .find_map(|(s, n)| (*s == word).then_some(n))
    .ok_or(bad)?;
    let year = parts.next().and_then(|s| s.parse().ok()).ok_or(bad)?;
    NaiveDate::from_ymd_opt(year, month, day).ok_or(bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_closed_accounts_are_not_payments() {
        let form = "Справка о закрытии счёта\nОсновные условия и основание закрытия:\nВид Счёта: Тестовый\nНомер Счёта: TEST\nДата открытия Счёта: 01 января 2026 г.\nСумма выплаченных процентов по Счёту: 1,23 руб.\nДата закрытия Счёта: 02 марта 2026 г.\nОснование закрытия Счёта: заявление\nС уважением";
        let r = parse_text(&format!("{form}\n{}\n{form}", form.replace("1,23", "?"))).unwrap();
        assert_eq!(r.parsed.len(), 2);
        assert_eq!(r.unparsed.len(), 1);
        assert_eq!(r.parsed[1].interest_paid_minor, 123);
    }
}
