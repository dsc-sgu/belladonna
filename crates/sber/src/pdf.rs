//! Двухстрочные операции в PDF-выписке Сбера.

use std::{path::Path, sync::LazyLock};

use chrono::{NaiveDate, NaiveDateTime};
use regex::Regex;

use crate::{Operation, OperationKind, Statement};

static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(\d{2}\.\d{2}\.\d{4}\s+\d{2}:\d{2})\s+(.+?)\s{2,}([+−-]?[\d\s]+?[.,]\d{2})\s{2,}([−-]?[\d\s]+[.,]\d{2})$"
).unwrap()
});
static TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{2}\.\d{2}\.\d{4})\s+(\d+)\s+(.+)$").unwrap());
static PARTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Перевод (?:от|для)\s+([А-ЯЁ])\.\s*([А-ЯЁ][а-яё]+)").unwrap());
static OWN_TRANSFER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Перевод (?:из|на) [A-ZА-Я]").unwrap());
static CITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(?:MOSCOW|MOSKVA|SARATOV|SANKT-PETERBU\w*|Kaliningrad|Zelenogradsk|g\.\s*\w+|[A-Z][a-z]+grad)\s+"
).unwrap()
});

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Не удалось прочитать PDF: {0}")]
    Pdf(#[from] statement_pdf::Error),
    #[error("Некорректная выписка Сбера: {0}")]
    Invalid(&'static str),
    #[error("Операции не сходятся с итогами выписки Сбера")]
    TotalsMismatch,
}

/// Читает операции и сверяет зачисления и списания с печатными итогами.
///
/// # Errors
/// Возвращает ошибку, если не удалось прочитать PDF или разобрать выписку.
pub fn parse(path: impl AsRef<Path>) -> Result<Statement, Error> {
    parse_text(&statement_pdf::read_text(path)?)
}

fn parse_text(text: &str) -> Result<Statement, Error> {
    let mut incoming = None;
    let mut outgoing = None;
    let mut totals = (0_i64, 0_i64);
    let mut operations = Vec::new();
    let mut lines = text.lines().map(str::trim).peekable();
    while let Some(line) = lines.next() {
        for (label, total) in [("Пополнение", &mut incoming), ("Списание", &mut outgoing)]
        {
            if let Some(rest) = line.strip_prefix(label)
                && rest.starts_with(|c: char| c == ':' || c.is_whitespace())
            {
                let value = kopecks(rest.trim_start().trim_start_matches(':'))?;
                if value < 0 || total.replace(value).is_some() {
                    return Err(Error::Invalid("итог выписки"));
                }
            }
        }
        let Some(head) = HEAD.captures(line) else {
            if line
                .split_whitespace()
                .nth(1)
                .is_some_and(|s| s.as_bytes().get(2) == Some(&b':'))
                && line.as_bytes().get(2) == Some(&b'.')
                && !limit_change(line)
            {
                return Err(Error::Invalid("первая строка операции"));
            }
            continue;
        };
        if limit_change(&head[2]) {
            continue;
        }
        if lines.peek() == Some(&"") {
            lines.next();
        }
        let tail = lines
            .next()
            .and_then(|next| TAIL.captures(next))
            .ok_or(Error::Invalid("вторая строка операции"))?;
        if limit_change(&tail[3]) {
            continue;
        }
        let op = operation(&head, &tail)?;
        if op.amount > 0 {
            totals.0 = totals
                .0
                .checked_add(op.amount)
                .ok_or(Error::TotalsMismatch)?;
        } else {
            totals.1 = totals
                .1
                .checked_sub(op.amount)
                .ok_or(Error::TotalsMismatch)?;
        }
        operations.push(op);
    }
    let incoming = incoming.ok_or(Error::Invalid("нет итога пополнений"))?;
    let outgoing = outgoing.ok_or(Error::Invalid("нет итога списаний"))?;
    if totals != (incoming, outgoing) {
        return Err(Error::TotalsMismatch);
    }
    Ok(Statement {
        incoming,
        outgoing,
        operations,
    })
}

fn limit_change(text: &str) -> bool {
    text.to_lowercase().contains("кредитного лимита")
}

fn kopecks(value: &str) -> Result<i64, Error> {
    let compact: String = value
        .trim()
        .trim_end_matches('₽')
        .split_whitespace()
        .collect();
    let (rub, kop) = compact
        .split_once([',', '.'])
        .ok_or(Error::Invalid("сумма"))?;
    if kop.len() != 2 || !kop.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid("копейки"));
    }
    let rub = rub.replace('−', "-");
    format!("{rub}{kop}")
        .parse()
        .map_err(|_| Error::Invalid("сумма"))
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn operation(head: &regex::Captures<'_>, tail: &regex::Captures<'_>) -> Result<Operation, Error> {
    let amount = kopecks(&head[3])?;
    let amount = if amount > 0 && !head[3].starts_with('+') {
        -amount
    } else {
        amount
    };
    let category = squash(head[2].split('•').next().unwrap_or_default());
    let description = squash(&tail[3]);
    let kind = classify(&category, &description);
    let merchant = (kind == OperationKind::Card).then(|| merchant_name(&description).to_owned());
    let counterparty = PARTY
        .captures(&description)
        .map(|p| format!("{} {}.", &p[2], &p[1]));
    Ok(Operation {
        time: NaiveDateTime::parse_from_str(&squash(&head[1]), "%d.%m.%Y %H:%M")
            .map_err(|_| Error::Invalid("дата операции"))?,
        processed_on: NaiveDate::parse_from_str(&tail[1], "%d.%m.%Y")
            .map_err(|_| Error::Invalid("дата обработки"))?,
        authorization_code: tail[2].to_owned(),
        amount,
        balance: kopecks(&head[4])?,
        category,
        description,
        kind,
        merchant,
        counterparty,
    })
}

fn classify(category: &str, description: &str) -> OperationKind {
    use OperationKind as K;
    if description.to_lowercase().contains("банкомат") || category.contains("Выдача наличных")
    {
        return K::Atm;
    }
    if matches!(
        category,
        "Перевод на карту"
            | "Перевод СБП"
            | "Перевод с карты"
            | "Переводы"
            | "Прочие операции"
            | "Перевод другому человеку"
    ) {
        return if OWN_TRANSFER.is_match(description) {
            K::OwnTransfer
        } else {
            K::Transfer
        };
    }
    if category.contains("Комиссия") || description.contains("Комиссия") {
        K::Fee
    } else if category.contains("Внесение") || category.contains("Зачисление") {
        K::Transfer
    } else {
        K::Card
    }
}

fn merchant_name(description: &str) -> &str {
    static CARD_SUFFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\.\s*Операция по (?:карте|счету)").unwrap());
    let name = CARD_SUFFIX
        .find(description)
        .map_or(description, |m| &description[..m.start()]);
    if let Some(city) = CITY.find(name) {
        return &name[city.end()..];
    }
    if let Some((city, rest)) = name.split_once(' ')
        && city.len() >= 3
        && city.bytes().all(|b| b.is_ascii_uppercase())
        && rest.starts_with(|c: char| c.is_ascii_uppercase())
    {
        return rest;
    }
    name
}

#[cfg(test)]
mod tests;
