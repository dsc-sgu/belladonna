use super::{Entry, FileError, RowError, date, money};
use chrono::NaiveTime;
use regex::Regex;

pub(super) fn parse(text: &str, credit: bool) -> Result<(Vec<Entry>, Vec<RowError>), FileError> {
    let mut parsed = Vec::new();
    let mut unparsed = Vec::new();
    let mut block = String::new();
    let mut first = 0;
    let mut card = None;
    let mut table = false;
    let mut seen = false;
    let mut finish = |block: &mut String, line, card: Option<&str>| {
        if block.is_empty() {
            return;
        }
        let raw = std::mem::take(block);
        let raw = raw.trim_end_matches(['\r', '\n']);
        match entry(raw, credit, card) {
            Ok(e) => parsed.push(e),
            Err(reason) => unparsed.push(RowError {
                line,
                raw: raw.into(),
                reason: reason.into(),
            }),
        }
    };
    for (i, line) in text.split_inclusive('\n').enumerate() {
        let l = line.trim();
        if l.starts_with("Дата и время") && l.contains("Сумма") {
            table = true;
            seen = true;
            continue;
        }
        if credit && l.starts_with("Операции по карте") {
            finish(&mut block, first, card.as_deref());
            card = re!(r"№\s*([\d*]+)").captures(l).map(|c| c[1].to_owned());
            table = false;
            continue;
        }
        if !table {
            continue;
        }
        if l.starts_with("Пополнения:")
            || l.starts_with("АО «") && l.contains("лицензи")
            || l.starts_with("С уважением")
        {
            finish(&mut block, first, card.as_deref());
            table = false;
            continue;
        }
        if l.starts_with("операции") && (l.contains("обработки") || l.contains("списания"))
        {
            continue;
        }
        if l.is_empty() && block.is_empty() {
            continue;
        }
        if re!(r"^\d{1,2}[./-]\d{1,2}[./-]").is_match(l) {
            finish(&mut block, first, card.as_deref());
        }
        if block.is_empty() {
            first = i + 1;
        }
        block.push_str(line);
    }
    finish(&mut block, first, card.as_deref());
    if !seen {
        return Err(FileError::Invalid("нет таблицы операций"));
    }
    Ok((parsed, unparsed))
}
fn time(s: &str) -> Result<NaiveTime, &'static str> {
    NaiveTime::parse_from_str(s, "%H:%M").map_err(|_| "время операции")
}
fn entry(raw: &str, credit: bool, section_card: Option<&str>) -> Result<Entry, &'static str> {
    let mut lines = raw.lines();
    let head = lines.next().ok_or("нет строки")?;
    let cols: Vec<_> = re!(r"[ \t]{2,}").split(head.trim()).collect();
    let (mut description, amount, original, card, when, posted) = if credit {
        let [when, posted, description, orig, amt] = cols.as_slice() else {
            return Err("колонки кредитной выписки");
        };
        let signed = |s: &str| {
            let mut m = money(s).ok_or("сумма")?;
            if !s.starts_with('+') {
                m.minor = -m.minor.checked_abs().ok_or("сумма")?;
            }
            Ok::<_, &'static str>(m)
        };
        (
            description.to_string(),
            signed(amt)?,
            signed(orig)?,
            section_card.map(str::to_owned),
            *when,
            *posted,
        )
    } else {
        let [when, posted, orig, amt, description @ .., card] = cols.as_slice() else {
            return Err("колонки справки");
        };
        // В названии продавца бывают пробелы шириной с разделитель колонок.
        if description.is_empty() {
            return Err("нет описания операции");
        }
        (
            description.join(" "),
            money(amt).ok_or("сумма в валюте карты")?,
            money(orig).ok_or("сумма операции")?,
            (*card != "—").then(|| card.to_string()),
            *when,
            *posted,
        )
    };
    let mut when = when.split_whitespace();
    let date_value = when.next().and_then(date).ok_or("дата операции")?;
    let mut timestamp = when.next().map(time).transpose()?;
    let mut posted_time = None;
    if !credit {
        let times = lines.next().ok_or("нет строки времени")?;
        let (_, [a, b, tail]) = re!(r"^\s*(\d{2}:\d{2})\s+(\d{2}:\d{2})(.*)$")
            .captures(times)
            .ok_or("нет двух времён")?
            .extract();
        timestamp = Some(time(a)?);
        posted_time = Some(time(b)?);
        description.push(' ');
        description.push_str(tail.trim());
    }
    for l in lines {
        description.push(' ');
        description.push_str(l.trim());
    }
    Ok(Entry {
        date: date_value,
        time: timestamp,
        posted_on: date(posted).ok_or("дата обработки")?,
        posted_time,
        amount,
        original,
        card,
        description: description.split_whitespace().collect::<Vec<_>>().join(" "),
        raw: raw.into(),
    })
}
