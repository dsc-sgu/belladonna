//! В расширенной форме обе даты идут в одной колонке, друг под другом.

use chrono::NaiveDateTime;
use regex::Regex;

use super::{Operation, OperationKind, base_operation, kopecks};

fn columns(line: &str) -> impl Iterator<Item = &str> {
    regex!(r"[ \t]{2,}").split(line.trim())
}

pub(super) fn starts_row(line: &str) -> bool {
    // У строки обработки не более трёх колонок: дата, хвост номера, назначение.
    columns(line).nth(3).is_some()
}

pub(super) fn operation(source: &str) -> Result<Operation, &'static str> {
    let mut lines = source.lines().filter(|l| !l.trim().is_empty());
    let fields: Vec<_> = columns(lines.next().ok_or("начало операции")?).collect();
    let [time, number, purpose, amount, original, balance] = fields.as_slice() else {
        return Err("колонки расширенной формы");
    };
    let mut second = columns(lines.next().ok_or("нет даты обработки")?);
    let processed = NaiveDateTime::parse_from_str(
        second.next().ok_or("нет даты обработки")?,
        "%d.%m.%Y %H:%M:%S",
    )
    .map_err(|_| "дата обработки")?;
    let mut document = (*number).to_owned();
    let tail = second.next();
    let mut continuation = second.next();
    if number.bytes().all(|b| b.is_ascii_digit()) {
        // При пустой ячейке номера вторая колонка уже относится к назначению.
        if let Some(suffix) = tail.filter(|s| {
            s.len() <= 2
                && (10..=11).contains(&(number.len() + s.len()))
                && s.bytes().all(|b| b.is_ascii_digit())
        }) {
            document.push_str(suffix);
        } else if continuation.is_some() {
            return Err("номер документа");
        } else {
            continuation = tail;
        }
    } else {
        // UUID может занимать до пяти строк. Собираем только полный идентификатор.
        document.push_str(tail.ok_or("номер документа")?);
        while document.len() < 36 {
            document.push_str(lines.next().ok_or("номер документа")?.trim());
        }
        if !regex!(r"(?i)^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$").is_match(&document) {
            return Err("номер документа");
        }
    }
    let description = std::iter::once(*purpose)
        .chain(continuation)
        .chain(lines)
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    let (amount, currency) = money(amount, true)?;
    let (original, original_currency) = money(original, true)?;
    let (balance, balance_currency) = money(balance, false)?;
    if !matches!(currency, "₽" | "RUB") || !matches!(balance_currency, "₽" | "RUB") {
        return Err("валюта рублёвой колонки");
    }
    let mut op = base_operation(source, document, time, description, amount)?;
    op.processed_at = Some(processed);
    op.balance_after = Some(balance);
    op.original_amount = Some((original, original_currency.to_owned()));
    if op.kind == OperationKind::Other && amount < 0 {
        classify_debit(&mut op);
    }
    Ok(op)
}

// В расширенной форме вместо полного назначения покупки бывает только название магазина.
fn classify_debit(op: &mut Operation) {
    let purpose = op.description.to_lowercase();
    op.kind = if purpose.starts_with("перевод") {
        OperationKind::Transfer
    } else if purpose.starts_with("снятие наличных") || purpose.starts_with("выдача наличных")
    {
        OperationKind::Atm
    } else if purpose.starts_with("комиссия") {
        OperationKind::Fee
    } else if purpose.starts_with("погашение") {
        OperationKind::CreditRepay
    } else if op.counterparty.is_some()
        || purpose.is_empty()
        || ["возврат", "пополнение", "отмена", "корректировка"]
            .iter()
            .any(|prefix| purpose.starts_with(prefix))
    {
        OperationKind::Other
    } else {
        op.merchant = Some(op.description.clone());
        OperationKind::Card
    };
}

fn money(cell: &str, signed: bool) -> Result<(i64, &str), &'static str> {
    let (_, [value, currency]) =
        regex!(r"^([+-]?[\d \x{a0}]+[.,]\d{2})\s*(₽|USD|EUR|CNY|RUB|[$€¥])$")
            .captures(cell)
            .ok_or("денежная колонка")?
            .extract();
    if signed && !value.starts_with(['+', '-']) {
        return Err("знак суммы операции");
    }
    Ok((kopecks(value)?, currency))
}
