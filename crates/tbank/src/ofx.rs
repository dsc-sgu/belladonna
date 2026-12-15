//! OFX 2.x (XML). Особые значения MEMO и нулевой кэшбэк относятся только к T-BANK.
use crate::csv::{self, RowError};
use chrono::{FixedOffset, NaiveDate, NaiveTime};
use roxmltree::{Document, Node};
use std::{fs, path::Path};

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("Не удалось прочитать OFX: {0}")]
    Read(#[from] std::io::Error),
    #[error("Ошибка XML в OFX: {0}")]
    Xml(#[from] roxmltree::Error),
    #[error("Некорректная выписка OFX: {0}")]
    Invalid(&'static str),
}

#[derive(Debug)]
pub struct Report {
    pub statements: Vec<Statement>,
    pub unparsed: Vec<RowError>,
}

#[derive(Debug)]
pub struct Statement {
    pub account_tag: &'static str,
    pub bank_id: Option<String>,
    pub branch_id: Option<String>,
    pub account_id: String,
    pub account_type: Option<String>,
    pub currency: String,
    pub start: Option<Timestamp>,
    pub end: Option<Timestamp>,
    pub entries: Vec<Entry>,
    /// Только неденежные события. Ненулевой кэшбэк остаётся в entries.
    pub bonuses: Vec<Entry>,
}

#[derive(Debug)]
pub struct Timestamp {
    pub date: NaiveDate,
    pub time: Option<NaiveTime>,
    pub offset: Option<FixedOffset>,
    pub raw: String,
}

#[derive(Debug)]
pub struct Entry {
    pub fitid: String,
    pub transaction_type: Option<String>,
    /// В выгрузке Т-Банка это местное время операции, не отдельная дата проводки.
    pub posted: Timestamp,
    pub amount_minor: i64,
    pub name: Option<String>,
    pub memo: Option<String>,
    pub category: Option<String>,
    pub currency: Option<Currency>,
    pub raw: String,
}

#[derive(Debug)]
pub struct Currency {
    pub symbol: String,
    /// Десятичное значение банка без потери точности при переводе в float.
    pub rate: String,
}

/// # Errors
/// Ошибка чтения UTF-8 или разбора документа. Ошибки отдельных операций входят в отчёт.
pub fn parse(path: impl AsRef<Path>) -> Result<Report, FileError> {
    parse_text(&fs::read_to_string(path)?)
}

/// # Errors
/// Возвращает ошибку при нарушении структуры XML, ошибке банка или отсутствии счёта.
pub fn parse_text(text: &str) -> Result<Report, FileError> {
    let doc = Document::parse(text)?;
    let root = doc.root_element();
    if !root.has_tag_name("OFX") {
        return Err(FileError::Invalid("ожидался документ OFX"));
    }
    let mut report = Report {
        statements: Vec::new(),
        unparsed: Vec::new(),
    };
    let fid = root
        .descendants()
        .find(|n| n.has_tag_name("FID"))
        .and_then(|n| n.text());
    for node in root.descendants().filter(Node::is_element) {
        let tag = match node.tag_name().name() {
            "STMTRS" => "BANKACCTFROM",
            "CCSTMTRS" => "CCACCTFROM",
            "STATUS" if field(node, "CODE")? != Some("0") => {
                return Err(FileError::Invalid("банк вернул ошибку"));
            }
            _ => continue,
        };
        let statement = statement(node, tag, fid, &mut report.unparsed)?;
        report.statements.push(statement);
    }
    if report.statements.is_empty() {
        return Err(FileError::Invalid("нет выписок по счетам"));
    }
    Ok(report)
}

fn child<'a, 'i>(node: Node<'a, 'i>, tag: &'static str) -> Result<Option<Node<'a, 'i>>, FileError> {
    let mut nodes = node.children().filter(|n| n.has_tag_name(tag));
    let first = nodes.next();
    if nodes.next().is_some() {
        return Err(FileError::Invalid(tag));
    }
    Ok(first)
}

fn field<'a>(node: Node<'a, '_>, tag: &'static str) -> Result<Option<&'a str>, FileError> {
    let Some(n) = child(node, tag)? else {
        return Ok(None);
    };
    if n.children().any(|c| c.is_element()) {
        return Err(FileError::Invalid(tag));
    }
    Ok(n.text().map(str::trim).filter(|v| !v.is_empty()))
}

fn required<'a>(node: Node<'a, '_>, tag: &'static str) -> Result<&'a str, FileError> {
    field(node, tag)?.ok_or(FileError::Invalid(tag))
}

fn statement(
    node: Node<'_, '_>,
    tag: &'static str,
    fid: Option<&str>,
    errors: &mut Vec<RowError>,
) -> Result<Statement, FileError> {
    let account = child(node, tag)?.ok_or(FileError::Invalid(tag))?;
    let list = child(node, "BANKTRANLIST")?.ok_or(FileError::Invalid("BANKTRANLIST"))?;
    let bank_id = field(account, "BANKID")?;
    let mut result = Statement {
        account_tag: tag,
        bank_id: bank_id.or(fid.map(str::trim)).map(str::to_owned),
        branch_id: field(account, "BRANCHID")?.map(str::to_owned),
        account_id: required(account, "ACCTID")?.into(),
        account_type: field(account, "ACCTTYPE")?.map(str::to_owned),
        currency: required(node, "CURDEF")?.into(),
        start: field(list, "DTSTART")?.map(timestamp).transpose()?,
        end: field(list, "DTEND")?.map(timestamp).transpose()?,
        entries: Vec::new(),
        bonuses: Vec::new(),
    };
    let doc = node.document();
    for row in list.children().filter(|n| n.has_tag_name("STMTTRN")) {
        let raw = &doc.input_text()[row.range()];
        match entry(row, raw, bank_id == Some("T-BANK")) {
            Ok(e) if e.amount_minor == 0 => result.bonuses.push(e),
            Ok(e) => result.entries.push(e),
            Err(e) => errors.push(RowError {
                line: doc.text_pos_at(row.range().start).row as usize,
                raw: raw.into(),
                reason: e.to_string(),
            }),
        }
    }
    Ok(result)
}

fn entry(node: Node<'_, '_>, raw: &str, tbank: bool) -> Result<Entry, FileError> {
    let amount = required(node, "TRNAMT")?;
    let amount_minor = csv::minor_units(amount)
        .filter(|&m| m != i64::MIN)
        .ok_or(FileError::Invalid("TRNAMT"))?;
    let transaction_type = field(node, "TRNTYPE")?;
    let memo = field(node, "MEMO")?;
    let category = memo.filter(|_| tbank);
    if amount_minor == 0 && !(category == Some("Бонусы") && transaction_type == Some("CREDIT"))
    {
        return Err(FileError::Invalid("нулевая сумма вне бонусного начисления"));
    }
    if tbank
        && matches!(
            (transaction_type, amount_minor),
            (Some("CREDIT"), ..0) | (Some("DEBIT"), 1..)
        )
    {
        return Err(FileError::Invalid("знак суммы противоречит TRNTYPE"));
    }
    let currency = if let Some(c) = child(node, "CURRENCY")? {
        Some(Currency {
            symbol: required(c, "CURSYM")?.into(),
            rate: required(c, "CURRATE")?.into(),
        })
    } else {
        None
    };
    Ok(Entry {
        fitid: required(node, "FITID")?.into(),
        transaction_type: transaction_type.map(str::to_owned),
        posted: timestamp(required(node, "DTPOSTED")?)?,
        amount_minor,
        name: field(node, "NAME")?.map(str::to_owned),
        memo: memo.map(str::to_owned),
        category: category.map(str::to_owned),
        currency,
        raw: raw.into(),
    })
}

fn timestamp(raw: &str) -> Result<Timestamp, FileError> {
    let invalid = || FileError::Invalid("дата или время OFX");
    let (local, offset) = if let Some((local, zone)) = raw.split_once('[') {
        let zone = zone.strip_suffix(']').ok_or_else(invalid)?;
        let hours = zone.split(':').next().ok_or_else(invalid)?;
        let offset = hours
            .parse::<i32>()
            .ok()
            .and_then(|h| h.checked_mul(3600))
            .and_then(FixedOffset::east_opt)
            .ok_or_else(invalid)?;
        (local, Some(offset))
    } else {
        (raw, None)
    };
    let digits = local.split_once('.').map_or(local, |(digits, _)| digits);
    if !matches!(digits.len(), 8 | 14) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let day = local.get(..8).ok_or_else(invalid)?;
    let date = NaiveDate::parse_from_str(day, "%Y%m%d").map_err(|_| invalid())?;
    let time = match &local[8..] {
        "" => None,
        value => Some(NaiveTime::parse_from_str(value, "%H%M%S%.f").map_err(|_| invalid())?),
    };
    Ok(Timestamp {
        date,
        time,
        offset,
        raw: raw.into(),
    })
}
