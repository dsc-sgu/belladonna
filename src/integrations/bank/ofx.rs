use crate::domain::MoneyCents;
use crate::{Error, Result};

pub(crate) struct Statement {
    pub(crate) account_key: String,
    pub(crate) currency: String,
    pub(crate) account_type: Option<String>,
    pub(crate) start: Option<String>,
    pub(crate) end: Option<String>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) bonuses: Vec<tbank::ofx::Entry>,
}

pub(crate) struct Entry {
    pub(crate) external_key: String,
    pub(crate) accounting_date: String,
    pub(crate) posted_at_local: Option<String>,
    pub(crate) amount_minor: i64,
    pub(crate) counterparty: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) raw: String,
}

pub(crate) fn parse(text: &str) -> Result<Vec<Statement>> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    // Выписки OFX 1.x бывают без заголовка и без закрывающих тегов полей.
    if text.starts_with("<?") || (text.starts_with("<OFX") && text.contains("</CURDEF>")) {
        let report = tbank::ofx::parse_text(text).map_err(|error| match error {
            tbank::ofx::FileError::Invalid(reason) => Error::Invalid(reason),
            _ => Error::Invalid("Некорректный XML выписки OFX"),
        })?;
        if let Some(first) = report.unparsed.first() {
            return Err(Error::BankOfxRows {
                count: report.unparsed.len(),
                line: first.line,
                reason: first.reason.clone(),
            });
        }
        return report.statements.into_iter().map(xml_statement).collect();
    }
    parse_sgml(text)
}

fn xml_statement(group: tbank::ofx::Statement) -> Result<Statement> {
    if group.currency != "RUB" {
        return Err(Error::Invalid(
            "Текущий импорт OFX поддерживает выписки в RUB",
        ));
    }
    let account_key = serde_json::to_string(&(
        group.account_tag,
        group.bank_id,
        group.branch_id,
        group.account_id,
    ))?;
    let entries = group
        .entries
        .into_iter()
        .map(|operation| {
            let date = operation.posted.date;
            let posted_at_local = operation
                .posted
                .time
                .map(|time| date.and_time(time).format("%Y-%m-%dT%H:%M:%S").to_string());
            Entry {
                external_key: operation.fitid,
                accounting_date: date.to_string(),
                posted_at_local,
                amount_minor: operation.amount_minor,
                counterparty: operation
                    .name
                    .or(operation.memo.filter(|_| operation.category.is_none())),
                category: operation.category,
                raw: operation.raw,
            }
        })
        .collect();
    Ok(Statement {
        account_key,
        currency: group.currency,
        account_type: group.account_type,
        start: group.start.map(|t| t.raw),
        end: group.end.map(|t| t.raw),
        entries,
        bonuses: group.bonuses,
    })
}

fn field<'a>(input: &'a str, tag: &str) -> Option<&'a str> {
    let (_, value) = input.split_once(&format!("<{tag}>"))?;
    let value = value.split('<').next()?.trim();
    (!value.is_empty()).then_some(value)
}

fn required<'a>(input: &'a str, tag: &str) -> Result<&'a str> {
    field(input, tag).ok_or(Error::Invalid(
        "В выписке OFX отсутствует обязательное поле",
    ))
}

fn sections<'a>(mut input: &'a str, tag: &str) -> Result<Vec<&'a str>> {
    let opening = format!("<{tag}>");
    let closing = format!("</{tag}>");
    let mut found = Vec::new();
    while let Some((_, rest)) = input.split_once(&opening) {
        let (section, tail) = rest
            .split_once(&closing)
            .ok_or(Error::Invalid("Незакрытый раздел выписки OFX"))?;
        if section.contains(&opening) {
            return Err(Error::Invalid("Повторное открытие раздела OFX"));
        }
        found.push(section);
        input = tail;
    }
    Ok(found)
}

fn parse_entry(raw: &str) -> Result<Entry> {
    let posted = required(raw, "DTPOSTED")?;
    let digits = posted
        .get(..8)
        .ok_or(Error::Invalid("Некорректная дата OFX"))?;
    let date = time::Date::parse(
        digits,
        time::macros::format_description!("[year][month][day]"),
    )
    .map_err(|_| Error::Invalid("Некорректная дата OFX"))?;
    let posted_at_local = posted
        .get(..14)
        .map(|local| {
            let local = time::PrimitiveDateTime::parse(
                local,
                time::macros::format_description!("[year][month][day][hour][minute][second]"),
            )
            .map_err(|_| Error::Invalid("Некорректное время операции OFX"))?;
            local
                .format(time::macros::format_description!(
                    "[year]-[month]-[day]T[hour]:[minute]:[second]"
                ))
                .map_err(|_| Error::Invalid("Некорректное время операции OFX"))
        })
        .transpose()?;
    let amount_minor = signed_bank_amount(required(raw, "TRNAMT")?)?;
    if amount_minor == 0 {
        return Err(Error::Invalid("Движение OFX должно иметь ненулевую сумму"));
    }
    Ok(Entry {
        external_key: required(raw, "FITID")?.to_owned(),
        accounting_date: date.to_string(),
        posted_at_local,
        amount_minor,
        counterparty: field(raw, "NAME")
            .or_else(|| field(raw, "MEMO"))
            .map(str::to_owned),
        category: None,
        raw: raw.to_owned(),
    })
}

pub(super) fn signed_bank_amount(value: &str) -> Result<i64> {
    let sign = if value.starts_with('-') { -1 } else { 1 };
    let absolute = value.strip_prefix(['-', '+']).unwrap_or(value);
    let absolute = if let Some((whole, fraction)) = absolute.split_once('.') {
        &absolute[..whole.len() + 1 + fraction.trim_end_matches('0').len()]
    } else {
        absolute
    };
    Ok(MoneyCents::rubles(absolute)
        .map_err(|_| {
            Error::Invalid("Сумма банковской операции должна быть указана с точностью до копейки")
        })?
        .get()
        * sign)
}

fn parse_sgml(text: &str) -> Result<Vec<Statement>> {
    let [body]: [&str; 1] = sections(text, "OFX")?
        .try_into()
        .map_err(|_: Vec<_>| Error::Invalid("В файле должен быть один документ OFX"))?;
    let mut result = Vec::new();
    for (response_tag, account_tag) in [("STMTRS", "BANKACCTFROM"), ("CCSTMTRS", "CCACCTFROM")] {
        for statement in sections(body, response_tag)? {
            let currency = required(statement, "CURDEF")?;
            if currency != "RUB" {
                return Err(Error::Invalid(
                    "Текущий импорт OFX поддерживает выписки в RUB",
                ));
            }
            let accounts = sections(statement, account_tag)?;
            let [account] = accounts.as_slice() else {
                return Err(Error::Invalid("В разделе OFX должен быть один счёт"));
            };
            let account_key = serde_json::to_string(&(
                account_tag,
                field(account, "BANKID").or_else(|| field(body, "FID")),
                field(account, "BRANCHID"),
                required(account, "ACCTID")?,
            ))?;
            let entries = sections(statement, "STMTTRN")?
                .into_iter()
                .map(parse_entry)
                .collect::<Result<Vec<_>>>()?;
            result.push(Statement {
                account_key,
                currency: currency.to_owned(),
                account_type: field(account, "ACCTTYPE").map(str::to_owned),
                start: field(statement, "DTSTART").map(str::to_owned),
                end: field(statement, "DTEND").map(str::to_owned),
                entries,
                bonuses: Vec::new(),
            });
        }
    }
    if result.is_empty() {
        return Err(Error::Invalid("В файле отсутствует банковская выписка OFX"));
    }
    Ok(result)
}
