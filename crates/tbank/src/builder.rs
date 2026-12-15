use std::collections::HashMap;

use chrono::{DateTime, FixedOffset, NaiveDate, Timelike};

use crate::{BankOperation, Money, Operation, csv, ofx, pdf};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BuildError {
    #[error("Ожидалась выписка OFX Т-Банка")]
    OtherBank,
    #[error("В OFX есть неразобранные операции: {0}")]
    IncompleteOfx(usize),
    #[error("Для одного счёта и FITID указаны разные суммы, валюты или время")]
    ConflictingEntry,
    #[error("Для операции OFX нужны дата, время и смещение относительно UTC")]
    MissingTimestamp,
}

/// Собирает операции одного клиента из произвольного числа выписок Т-Банка.
/// Только OFX создаёт движения, CSV и PDF дополняют их в любом порядке.
///
/// ```no_run
/// # fn example() -> Result<(), Box<dyn std::error::Error>> {
/// let ofx = tbank::ofx::parse("operations.ofx")?;
/// let csv = tbank::csv::parse("operations.csv")?;
/// let rows: Vec<tbank::BankOperation> = tbank::Builder::new()
///     .csv(&csv)
///     .ofx(&ofx)?
///     .build();
/// # Ok(()) }
/// ```
#[derive(Debug, Default)]
#[must_use]
pub struct Builder<'a> {
    rows: Vec<Primary<'a>>,
    identities: HashMap<(&'a str, &'a str), usize>,
    csv: Vec<&'a csv::ParseReport<Operation>>,
    pdf: Vec<&'a pdf::Report>,
}

#[derive(Debug)]
struct Primary<'a> {
    statement: &'a ofx::Statement,
    entry: &'a ofx::Entry,
    time: DateTime<FixedOffset>,
}

impl<'a> Builder<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Добавляет первичную выписку. Перекрывающиеся периоды не дублируют операции.
    ///
    /// # Errors
    /// Неполная выписка, другой банк, конфликт одного идентификатора или отсутствие
    /// времени со смещением. Часовой пояс компьютера не используется.
    pub fn ofx(mut self, report: &'a ofx::Report) -> Result<Self, BuildError> {
        if !report.unparsed.is_empty() {
            return Err(BuildError::IncompleteOfx(report.unparsed.len()));
        }
        for statement in &report.statements {
            if statement.bank_id.as_deref() != Some("T-BANK") {
                return Err(BuildError::OtherBank);
            }
            for entry in &statement.entries {
                let posted = &entry.posted;
                let time = posted
                    .date
                    .and_time(posted.time.ok_or(BuildError::MissingTimestamp)?)
                    .and_local_timezone(posted.offset.ok_or(BuildError::MissingTimestamp)?)
                    .single()
                    .ok_or(BuildError::MissingTimestamp)?;
                let id = (statement.account_id.as_str(), entry.fitid.as_str());
                if let Some(&idx) = self.identities.get(&id) {
                    let prior = &self.rows[idx];
                    if prior.entry.amount_minor != entry.amount_minor
                        || prior.statement.currency != statement.currency
                        || prior.time != time
                        || prior.time.offset() != time.offset()
                    {
                        return Err(BuildError::ConflictingEntry);
                    }
                    continue;
                }
                self.identities.insert(id, self.rows.len());
                self.rows.push(Primary {
                    statement,
                    entry,
                    time,
                });
            }
        }
        Ok(self)
    }

    pub fn csv(mut self, report: &'a csv::ParseReport<Operation>) -> Self {
        self.csv.push(report);
        self
    }

    pub fn pdf(mut self, report: &'a pdf::Report) -> Self {
        self.pdf.push(report);
        self
    }

    /// Возвращает самостоятельные строки в порядке появления в OFX.
    /// Без OFX список пуст. Неоднозначные сведения не подставляются.
    #[must_use]
    pub fn build(self) -> Vec<BankOperation> {
        let mut index = HashMap::new();
        for (i, row) in self.rows.iter().enumerate() {
            index
                .entry((
                    row.time.date_naive(),
                    row.entry.amount_minor,
                    row.statement.currency.as_str(),
                ))
                .or_insert_with(Vec::new)
                .push(i);
        }
        let mut csv_matches = Matches::new(self.rows.len());
        for report in self.csv {
            csv_matches.add(&report.parsed, |op| {
                if !matches!(op.status.as_str(), "Ок" | "OK")
                    || op.amount.minor == 0
                    || op.time_precision != csv::TimePrecision::Second
                {
                    return None;
                }
                unique(&index, op.time.date(), &op.amount, |i| {
                    // В CSV нет смещения. Сравниваем локальную секунду OFX.
                    self.rows[i].time.time().num_seconds_from_midnight()
                        == op.time.time().num_seconds_from_midnight()
                })
            });
        }
        // Одно и то же время и сумма на разных CSV-счетах не доказывают совпадение.
        for rows in &mut csv_matches.rows {
            if agreed(rows, |r| Some(&r.account)).is_none() {
                rows.clear();
            }
        }
        let mut pdf_matches = Matches::new(self.rows.len());
        for report in self.pdf {
            pdf_matches.add(&report.parsed, |entry| {
                unique(&index, entry.date, &entry.amount, |i| {
                    let primary = &self.rows[i];
                    matches_pdf(primary, &report.document, entry, &csv_matches.rows[i])
                })
            });
        }
        self.rows
            .iter()
            .enumerate()
            .map(|(i, row)| row.operation(&csv_matches.rows[i], &pdf_matches.rows[i]))
            .collect()
    }
}

type Index<'a> = HashMap<(NaiveDate, i64, &'a str), Vec<usize>>;

fn unique(
    index: &Index<'_>,
    date: NaiveDate,
    amount: &Money,
    accept: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut candidates = index
        .get(&(date, amount.minor, amount.currency.as_str()))?
        .iter()
        .copied()
        .filter(|&i| accept(i));
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

// Две строки одного файла не могут занять одно движение. Повтор той же строки
// в другой выгрузке допустим, а противоречивые сведения не зависят от порядка файлов.
struct Matches<'a, T> {
    rows: Vec<Vec<&'a T>>,
    blocked: Vec<bool>,
}
impl<'a, T> Matches<'a, T> {
    fn new(len: usize) -> Self {
        Self {
            rows: vec![Vec::new(); len],
            blocked: vec![false; len],
        }
    }
    fn add(&mut self, rows: &'a [T], candidate: impl Fn(&T) -> Option<usize>) {
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            let Some(i) = candidate(row) else { continue };
            if self.blocked[i] {
                continue;
            }
            if seen.insert(i) {
                self.rows[i].push(row);
            } else {
                self.rows[i].clear();
                self.blocked[i] = true;
            }
        }
    }
}

fn matches_pdf(
    primary: &Primary<'_>,
    doc: &pdf::Document,
    entry: &pdf::Entry,
    csv: &[&Operation],
) -> bool {
    let id = &primary.statement.account_id;
    let same_account = match doc {
        pdf::Document::Movement(m) => id == &m.account || id == &m.contract,
        pdf::Document::Credit(c) => id == &c.contract,
    };
    let time = primary.time.time();
    same_account
        && entry
            .time
            .is_none_or(|t| t.hour() == time.hour() && t.minute() == time.minute())
        && csv.iter().all(|op| {
            op.original_amount
                .as_ref()
                .is_none_or(|a| a == &entry.original)
                && op
                    .card
                    .as_deref()
                    .zip(entry.card.as_deref())
                    .is_none_or(|(a, b)| a.chars().rev().take(4).eq(b.chars().rev().take(4)))
        })
}

// Противоречие в одном поле не отменяет остальные сведения из перекрывающихся выписок.
fn agreed<'a, T, V: Eq>(rows: &[&'a T], field: impl Fn(&'a T) -> Option<V>) -> Option<V> {
    let mut values = rows.iter().copied().filter_map(field);
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

impl Primary<'_> {
    fn operation(&self, csv: &[&Operation], pdf: &[&pdf::Entry]) -> BankOperation {
        let entry = self.entry;
        BankOperation {
            account_type: self.statement.account_type.clone(),
            account_name: agreed(csv, |r| Some(&r.account)).cloned(),
            status: agreed(csv, |r| Some(&r.status)).cloned(),
            transaction_type: entry.transaction_type.clone(),
            description: entry
                .name
                .as_ref()
                .or_else(|| {
                    agreed(csv, |r| {
                        (!r.description.is_empty()).then_some(&r.description)
                    })
                })
                .or_else(|| agreed(pdf, |r| Some(&r.description)))
                .cloned(),
            bank_category: entry
                .category
                .as_ref()
                .or_else(|| agreed(csv, |r| r.bank_category.as_ref()))
                .cloned(),
            user_category: agreed(csv, |r| r.user_category.as_ref()).cloned(),
            original_amount: agreed(csv, |r| r.original_amount.as_ref())
                .or_else(|| agreed(pdf, |r| Some(&r.original)))
                .cloned(),
            currency_symbol: entry.currency.as_ref().map(|c| c.symbol.clone()),
            exchange_rate: entry.currency.as_ref().map(|c| c.rate.clone()),
            posted_on: agreed(pdf, |r| Some(r.posted_on)),
            posted_time: agreed(pdf, |r| r.posted_time),
            kind: agreed(csv, |r| Some(r.kind)).or_else(|| {
                entry.category.as_deref().map(|category| {
                    csv::classify(category, entry.name.as_deref().unwrap_or_default())
                })
            }),
            card: agreed(csv, |r| r.card.as_ref())
                .or_else(|| agreed(pdf, |r| r.card.as_ref()))
                .cloned(),
            mcc: agreed(csv, |r| r.mcc.as_ref()).cloned(),
            message: agreed(csv, |r| r.message.as_ref()).cloned(),
            rounding: agreed(csv, |r| r.rounding.as_ref()).cloned(),
            rounded_amount: agreed(csv, |r| r.rounded_amount.as_ref()).cloned(),
            bonuses: agreed(csv, |r| r.bonuses.as_ref()).cloned(),
            analytics: agreed(csv, |r| r.analytics),
            ..BankOperation::new(
                "T-BANK".into(),
                self.statement.account_id.clone(),
                entry.fitid.clone(),
                self.time,
                Money {
                    minor: entry.amount_minor,
                    currency: self.statement.currency.clone(),
                },
            )
        }
    }
}
