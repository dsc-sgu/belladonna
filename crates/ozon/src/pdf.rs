//! «Справка о движении средств».

use std::{collections::HashSet, path::Path};

use chrono::{NaiveDate, NaiveDateTime};
use regex::Regex;

use crate::{Operation, OperationKind, ParseReport, RowError, Statement};

macro_rules! regex {
    ($pattern:literal) => {{
        static RE: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new($pattern).unwrap());
        &*RE
    }};
}

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("Не удалось прочитать PDF: {0}")]
    Pdf(#[from] statement_pdf::Error),
    #[error("Некорректная выписка: {0}")]
    Invalid(&'static str),
}

/// Читает выписку, сохраняя корректные операции и неразобранные записи отдельно.
/// Полноту отчёта проверяет [`ParseReport::is_complete`].
///
/// # Errors
/// Возвращает ошибку, если PDF не прочитан или не удалось разобрать реквизиты выписки.
pub fn parse(path: impl AsRef<Path>) -> Result<ParseReport<Operation>, FileError> {
    parse_text(&statement_pdf::read_text(path)?)
}

fn parse_text(text: &str) -> Result<ParseReport<Operation>, FileError> {
    if !text.contains("Справка о движении средств") {
        return Err(FileError::Invalid("вид документа"));
    }
    let identifier = |pattern: &Regex| {
        let mut values = pattern.captures_iter(text).map(|c| c.extract::<1>().1[0]);
        let first = values.next();
        if values.any(|value| Some(value) != first) {
            return Err(FileError::Invalid("разные реквизиты в одной выписке"));
        }
        Ok(first.map(str::to_owned))
    };
    let account = identifier(regex!(r"Номер лицевого сч[её]та:\s*№?\s*([0-9]{20})\b"))?;
    let contract = identifier(regex!(r"Номер договора:\s*№?\s*([\w-]+)"))?;
    if account.is_none() && contract.is_none() {
        return Err(FileError::Invalid("нет реквизитов счёта или договора"));
    }
    let period = regex!(r"Период выписки:\s*([\d.]+)\s*[–-]\s*([\d.]+)")
        .captures(text)
        .map(|c| {
            let date = |s: &str| {
                NaiveDate::parse_from_str(s, "%d.%m.%Y").map_err(|_| FileError::Invalid("период"))
            };
            Ok::<_, FileError>((date(&c[1])?, date(&c[2])?))
        })
        .transpose()?;
    let balance = |label: &str| {
        text.lines()
            .find_map(|line| line.trim().strip_prefix(label))
            .map(|s| kopecks(s.trim().trim_end_matches('₽')).map_err(FileError::Invalid))
            .transpose()
    };
    let incoming =
        balance("Итого зачислений за период:")?.ok_or(FileError::Invalid("итог зачислений"))?;
    let outgoing =
        balance("Итого списаний за период:")?.ok_or(FileError::Invalid("итог списаний"))?;
    let date_field = |pattern: &Regex| {
        pattern
            .captures(text)
            .map(|c| {
                NaiveDate::parse_from_str(&c[1], "%d.%m.%Y")
                    .map_err(|_| FileError::Invalid("дата реквизита"))
            })
            .transpose()
    };
    let statement = Statement {
        document_number: identifier(regex!(r"(?m)^№\s*([^\s]+)\s+от"))?,
        currency_label: identifier(regex!(r"(?m)^Валюта:[ \t]*(.+)$"))?,
        generated_at: regex!(r"Дата и время формирования документа:\s*([\d.]+ [\d:]+)")
            .captures(text)
            .map(|c| {
                NaiveDateTime::parse_from_str(&c[1], "%d.%m.%Y %H:%M:%S")
                    .map_err(|_| FileError::Invalid("дата формирования"))
            })
            .transpose()?,
        account_opened_on: date_field(regex!(r"открыт\s+([\d.]+)"))?,
        contract_date: date_field(regex!(r"Номер договора:[^\n]+? от ([\d.]+)"))?,
        account,
        contract,
        period,
        incoming,
        outgoing,
        opening_balance: balance("Входящий остаток:")?,
        closing_balance: balance("Исходящий остаток:")?,
    };
    let (parsed, unparsed) = parse_operations(text)?;
    Ok(ParseReport {
        statement,
        parsed,
        unparsed,
    })
}

fn parse_operations(text: &str) -> Result<(Vec<Operation>, Vec<RowError>), FileError> {
    let mut parsed = Vec::new();
    let mut unparsed = Vec::new();
    let mut documents = HashSet::new();
    // Границы записи распознаём мягче, чем её поля: испорченное время или номер
    // не должны превращать следующую операцию в описание предыдущей.
    let candidate = regex!(
        r"^(?:\d{1,2}[./-]\d{1,2}[./-]\d{2,4}[ \t]+\S|(?:\S+\s+)?\d{1,2}:\d{2}(?::\d{2})?\s+\d+\b)"
    );
    let mut lines = text.split_inclusive('\n').enumerate();
    lines
        .find(|(_, l)| l.contains("Дата операции") && l.contains("Назначение платежа"))
        .ok_or(FileError::Invalid("нет таблицы операций"))?;
    let mut current = String::new();
    let mut first_line = 0;
    let mut finish = |line, block: &str| {
        let raw = block.trim_end_matches(['\n', '\r']);
        let result = operation(raw).and_then(|op| {
            if documents.insert(op.document.clone()) {
                Ok(op)
            } else {
                Err("повтор номера документа")
            }
        });
        match result {
            Ok(op) => parsed.push(op),
            Err(reason) => unparsed.push(RowError {
                line,
                raw: raw.to_owned(),
                reason: reason.to_owned(),
            }),
        }
    };
    for (index, line) in lines {
        let trimmed = line.trim();
        if trimmed.starts_with("Итого зачислений за период:") {
            break;
        }
        if trimmed.starts_with("Российские рубли") && trimmed.ends_with("Валюта")
        {
            continue;
        }
        if candidate.is_match(trimmed) && !current.is_empty() {
            finish(first_line, &current);
            current.clear();
        }
        if current.is_empty() {
            if trimmed.is_empty() {
                continue;
            }
            first_line = index + 1;
        }
        current.push_str(line);
    }
    if !current.is_empty() {
        finish(first_line, &current);
    }
    Ok((parsed, unparsed))
}

fn kopecks(s: &str) -> Result<i64, &'static str> {
    let compact: String = s.split_whitespace().collect();
    let (rub, kop) = compact.split_once(['.', ',']).ok_or("сумма")?;
    if kop.len() != 2 || !kop.bytes().all(|b| b.is_ascii_digit()) {
        return Err("копейки");
    }
    format!("{rub}{kop}").parse().map_err(|_| "сумма")
}

fn operation(source: &str) -> Result<Operation, &'static str> {
    let head = regex!(r"^(\d{2}\.\d{2}\.\d{4})[ \t]+(\d{2}:\d{2}:\d{2})[ \t]+(\d+)\s+(?s:(.*))$");
    let (_, [date, time, doc, raw]) = head
        .captures(source.trim())
        .ok_or("начало операции")?
        .extract();
    let amounts =
        regex!(r"([-+][ \t\x{a0}]*[\d \t\x{a0}]+[.,]\d{2})[ \t\x{a0}]*(₽|USD|EUR|CNY|RUB|[$€¥])");
    // Банк печатает сумму в двух колонках. Одна строка соответствует одной операции.
    let mut columns = amounts.captures_iter(raw);
    let amount = columns.next().ok_or("нет суммы операции")?;
    if !matches!(&amount[2], "₽" | "RUB") {
        return Err("валюта рублёвой колонки");
    }
    let original_amount = columns
        .next()
        .map(|c| Ok::<_, &'static str>((kopecks(&c[1])?, c[2].to_owned())))
        .transpose()?;
    if columns.next().is_some() {
        return Err("неоднозначные денежные колонки");
    }
    let description = amounts
        .replace_all(raw, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut op = Operation {
        raw: source.to_owned(),
        document: doc.to_owned(),
        time: NaiveDateTime::parse_from_str(&format!("{date} {time}"), "%d.%m.%Y %H:%M:%S")
            .map_err(|_| "дата операции")?,
        amount: kopecks(&amount[1])?,
        original_amount,
        purchased_at: None,
        accrual_period: None,
        counterparty: regex!(
            r"(?:Получатель|Отправитель):\s*([А-ЯЁ][а-яё]+)(?:\s+[А-ЯЁ][а-яё]+)*\s+([А-ЯЁ])\."
        )
        .captures(&description)
        .map(|c| format!("{} {}.", &c[1], &c[2])),
        description,
        kind: OperationKind::Other,
        merchant: None,
        card: None,
        reference: None,
        channel: None,
    };
    classify(&mut op);
    if matches!(op.kind, OperationKind::Card | OperationKind::CardRefund)
        && let Some(c) =
            regex!(r"дата\s*(\d{4}\s*-\s*\d{2}\s*-\s*\d{2})\s*время\s*(\d{2}:\d{2}:\d{2})")
                .captures(&op.description)
    {
        op.purchased_at = Some(
            NaiveDateTime::parse_from_str(
                &format!("{} {}", c[1].replace(' ', ""), &c[2]),
                "%Y-%m-%d %H:%M:%S",
            )
            .map_err(|_| "время покупки")?,
        );
    }
    if matches!(op.kind, OperationKind::Interest | OperationKind::Cashback)
        && let Some(c) = regex!(r"за период с\s*(\d{2}\.\d{2}\.\d{4})\s*по\s*(\d{2}\.\d{2}\.\d{4})")
            .captures(&op.description)
    {
        let date =
            |s: &str| NaiveDate::parse_from_str(s, "%d.%m.%Y").map_err(|_| "период начисления");
        op.accrual_period = Some((date(&c[1])?, date(&c[2])?));
    }
    Ok(op)
}

fn classify(op: &mut Operation) {
    use OperationKind as K;
    let desc = &op.description;
    let card = regex!(
        r"(Частичный возврат оплаты|Возврат оплаты|Оплата)\s*(?:товаров(?:/услуг)?|и услуг)?\s*по (?:\d+\s+)?(?:(кредитной) )?карте\s*(\d+)\s*сумма\s*[\d\s]+[.,]\d{2}\s*в\s+(.+?)\s+дата\s*\d{4}\s*-\s*\d{2}\s*-\s*\d{2}\s*время\s*\d{2}:\d{2}:\d{2}"
    );
    op.kind = if let Some(c) = card.captures(desc) {
        op.card = Some(c[3].to_owned());
        op.merchant = Some(c[4].trim().to_owned());
        op.channel = c.get(2).map(|_| "credit".to_owned());
        if matches!(&c[1], "Возврат оплаты" | "Частичный возврат оплаты")
        {
            K::CardRefund
        } else {
            K::Card
        }
    } else if let Some(c) =
        regex!(r"на Платформе Ozon[^,]*,\s*заказ\s*№\s*([\w\s-]+?)\.").captures(desc)
    {
        op.reference = Some(c[1].split_whitespace().collect());
        K::OzonOrder
    } else if regex!(
        r"(?i)кешб[эе]ка.*?за период с\s*\d{2}\.\d{2}\.\d{4}\s*по\s*\d{2}\.\d{2}\.\d{4}"
    )
    .is_match(desc)
    {
        K::Cashback
    } else if let Some(c) = regex!(r"банкомате ОЗОН Банка\s*(\d+)").captures(desc)
    {
        op.reference = Some(c[1].to_owned());
        K::Atm
    } else if desc.contains("Погашение кредита") || desc.contains("Погашение процентов по договору")
    {
        K::CreditRepay
    } else if desc.contains("Комиссия") {
        K::Fee
    } else if desc.contains("Выплата возмещений") {
        K::Cashback
    } else if let Some(c) =
        regex!(r"Выплата процентов по\s*(?:\d+\s+)?сч[её]ту\s*(\d+)").captures(desc)
    {
        op.reference = Some(c[1].to_owned());
        K::Interest
    } else if desc.contains("Перевод собственных средств") {
        K::OwnTransfer
    } else if let Some(c) =
        regex!(r"Перевод остатка в связи с закрытием сч[её]та\s*(\d+)").captures(desc)
    {
        op.reference = Some(c[1].to_owned());
        K::AccountClose
    } else if desc.contains("Перевод клиенту Банка") {
        K::Transfer
    } else if let Some(c) = regex!(r"Перевод\s*№?\s*([A-Za-z0-9-]+)").captures(desc) {
        op.reference = Some(c[1].to_owned());
        op.channel = regex!(r"по QR \((.+?)\)|через QR (СБП)")
            .captures(desc)
            .and_then(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_owned()));
        K::Transfer
    } else {
        K::Other
    };
}

#[cfg(test)]
mod tests;

mod closures;
pub use closures::{ClosureReport, parse_closures};
