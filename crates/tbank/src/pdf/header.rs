use super::{Credit, Document, FileError, Movement, Points, date, money};
use chrono::NaiveDate;
use regex::Regex;

struct Header<'a>(&'a str);
impl<'a> Header<'a> {
    fn value(&self, key: &'static str) -> Result<&'a str, FileError> {
        self.0
            .lines()
            .find_map(|l| l.trim().strip_prefix(key))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(FileError::Invalid(key))
    }
    fn amount(&self, key: &'static str) -> Result<i64, FileError> {
        let value = self.value(key)?;
        let end = value.find('₽').ok_or(FileError::Invalid(key))?;
        money(&value[..end + '₽'.len_utf8()])
            .map(|m| m.minor)
            .ok_or(FileError::Invalid(key))
    }
    fn day(&self, key: &'static str) -> Result<NaiveDate, FileError> {
        date(self.value(key)?).ok_or(FileError::Invalid(key))
    }
}
pub(super) fn parse(text: &str) -> Result<(Document, i64, i64), FileError> {
    let h = Header(text);
    let contract = h.value("Номер договора:")?.to_owned();
    if text.contains("Справка о движении средств") {
        let issue = re!(r"(?m)^Исх\.\s*№\s*(\S+)[ \t]+(\d{2}\.\d{2}\.\d{4})")
            .captures(text)
            .ok_or(FileError::Invalid("номер справки"))?;
        let period = re!(r"Движение средств за период с ([\d.]+) по ([\d.]+)")
            .captures(text)
            .ok_or(FileError::Invalid("период"))?;
        let period = (
            date(&period[1]).ok_or(FileError::Invalid("период"))?,
            date(&period[2]).ok_or(FileError::Invalid("период"))?,
        );
        Ok((
            Document::Movement(Movement {
                number: issue[1].into(),
                issued_on: date(&issue[2]).ok_or(FileError::Invalid("дата справки"))?,
                contract,
                contract_date: h.day("Дата заключения договора:")?,
                account: h.value("Номер лицевого счета:")?.into(),
                period,
            }),
            h.amount("Пополнения:")?,
            h.amount("Расходы:")?,
        ))
    } else if text.contains("Выписка по договору") {
        let summary = text.split("Операции по карте").next().unwrap_or(text);
        let h = Header(summary);
        let issued_on = text
            .split_whitespace()
            .next()
            .and_then(date)
            .ok_or(FileError::Invalid("дата выписки"))?;
        let balances = re!(r"(?m)^Баланс на ([\d.]+)[ \t]+([-+\d][\d .,+-]*₽)")
            .captures_iter(summary)
            .map(|c| {
                Ok::<_, FileError>((
                    date(&c[1]).ok_or(FileError::Invalid("дата баланса"))?,
                    money(&c[2]).ok_or(FileError::Invalid("баланс"))?.minor,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let [opening, closing] = balances.as_slice() else {
            return Err(FileError::Invalid("границы баланса"));
        };
        let points = |s: &str| {
            crate::csv::money(s, "points")
                .map(|m| m.minor)
                .ok_or(FileError::Invalid("баллы"))
        };
        let point_balances = re!(r"(?m)[ \t]{2,}Баланс на [\d.]+[ \t]+([\d ,.]+)$")
            .captures_iter(summary)
            .map(|c| points(&c[1]))
            .collect::<Result<Vec<_>, _>>()?;
        let [p0, p1] = point_balances.as_slice() else {
            return Err(FileError::Invalid("балансы баллов"));
        };
        let field = |re: &Regex| {
            re.captures(summary)
                .ok_or(FileError::Invalid("обороты баллов"))
                .and_then(|c| points(&c[1]))
        };
        let c = Credit {
            contract,
            issued_on,
            due_on: h.day("Оплатить до")?,
            minimum_payment_minor: h.amount("Минимальный платеж")?,
            limit_minor: h.amount("Кредитный лимит")?,
            opening: *opening,
            closing: *closing,
            points: Points {
                opening: *p0,
                closing: *p1,
                earned: field(re!(r"Начислено[ \t]+([\d ,.]+)"))?,
                spent: field(re!(r"Потрачено[ \t]+([\d ,.]+)"))?,
            },
        };
        let turnover = |label| -> Result<i64, FileError> {
            let l = summary
                .lines()
                .find_map(|l| l.strip_prefix('•')?.trim_start().strip_prefix(label))
                .ok_or(FileError::Invalid("обороты"))?;
            let end = l.find('₽').ok_or(FileError::Invalid("валюта оборотов"))?;
            money(&l[..end + '₽'.len_utf8()])
                .and_then(|m| m.minor.checked_abs())
                .ok_or(FileError::Invalid("обороты"))
        };
        Ok((
            Document::Credit(c),
            turnover("Поступления")?,
            turnover("Расходы")?,
        ))
    } else {
        Err(FileError::Invalid("вид документа"))
    }
}
