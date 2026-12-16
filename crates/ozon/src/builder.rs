use std::collections::BTreeMap;

use chrono::{DateTime, FixedOffset, TimeDelta};

use crate::{BankOperation, Money, Operation, OperationKind, ParseReport};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BuildError {
    #[error("В выписке есть неразобранные строки или не совпадают обороты")]
    IncompleteStatement,
    #[error("Остатки после операций не согласуются с суммами проводок")]
    InconsistentBalances,
    #[error("Нет номера счёта, договора или документа")]
    MissingIdentifier,
    #[error("Для одного счёта и документа указаны несовместимые суммы или время")]
    ConflictingEntry,
    #[error("Дата операции вне допустимого диапазона")]
    InvalidTimestamp,
}

/// Объединяет выписки Ozon Банка одного клиента по счёту (или договору) и документу.
/// Обе формы PDF самостоятельны. Если пояс не указан, считаем время московским
/// (UTC+03:00), не меняя исходные данные отчёта.
///
/// ```no_run
/// # fn example() -> Result<(), Box<dyn std::error::Error>> {
/// let first = ozon::pdf::parse("first.pdf")?;
/// let second = ozon::pdf::parse("second.pdf")?;
/// let rows: Vec<ozon::BankOperation> = ozon::Builder::new()
///     .pdf(&first)?
///     .pdf(&second)?
///     .build();
/// # Ok(()) }
/// ```
#[derive(Debug, Default)]
#[must_use]
pub struct Builder<'a> {
    groups: BTreeMap<(&'a str, &'a str), Group<'a>>,
}

impl<'a> Builder<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Добавляет PDF с указанным в выписке часовым поясом или МСК по умолчанию.
    ///
    /// # Errors
    /// Возвращает ошибку при неполном разборе, несогласованных остатках,
    /// отсутствии идентификаторов или конфликте повторных записей.
    pub fn pdf(mut self, report: &'a ParseReport<Operation>) -> Result<Self, BuildError> {
        if !report.is_complete() {
            return Err(BuildError::IncompleteStatement);
        }
        if report.running_balances_match() == Some(false) {
            return Err(BuildError::InconsistentBalances);
        }
        let statement = &report.statement;
        let offset = statement.operation_offset.unwrap_or(crate::MSK);
        let account = statement
            .account
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(statement.contract.as_deref().filter(|s| !s.is_empty()))
            .ok_or(BuildError::MissingIdentifier)?;
        for op in &report.parsed {
            if op.document.is_empty() {
                return Err(BuildError::MissingIdentifier);
            }
            let time = op
                .time
                .and_local_timezone(offset)
                .single()
                .ok_or(BuildError::InvalidTimestamp)?;
            self.groups
                .entry((account, &op.document))
                .or_insert_with(|| Group {
                    classic: Vec::new(),
                    extended: Vec::new(),
                    time,
                    amount: op.amount,
                })
                .add(op, time)?;
        }
        Ok(self)
    }

    /// Возвращает самостоятельные строки в порядке счёта и номера документа.
    #[must_use]
    pub fn build(mut self) -> Vec<BankOperation> {
        self.merge_overlapping_purchases();
        self.groups
            .into_iter()
            .map(|((account, document), group)| group.operation(account, document))
            .collect()
    }

    // При смене формы банк может сменить и номер документа. Сопоставляем только
    // одиночные пары одной секунды и сохраняем идентификатор расширенной формы.
    fn merge_overlapping_purchases(&mut self) {
        let mut candidates = BTreeMap::new();
        for (&key, group) in &self.groups {
            if group.amount >= 0 {
                continue;
            }
            candidates
                .entry((key.0, group.time, group.amount))
                .or_insert_with(Vec::new)
                .push(key);
        }
        for keys in candidates.values() {
            let &[a, b] = keys.as_slice() else { continue };
            let (old, new) = if self.groups[&a].extended.is_empty() {
                (a, b)
            } else {
                (b, a)
            };
            if self.groups[&old].matches_short_purchase(&self.groups[&new])
                && let Some(group) = self.groups.remove(&old)
                && let Some(target) = self.groups.get_mut(&new)
            {
                target.classic = group.classic;
            }
        }
    }
}

#[derive(Debug)]
struct Group<'a> {
    classic: Vec<&'a Operation>,
    extended: Vec<&'a Operation>,
    time: DateTime<FixedOffset>,
    amount: i64,
}

impl<'a> Group<'a> {
    fn matches_short_purchase(&self, new: &Self) -> bool {
        self.extended.is_empty()
            && new.classic.is_empty()
            && self
                .classic
                .iter()
                .all(|o| matches!(o.kind, OperationKind::Card | OperationKind::OzonOrder))
            && new
                .extended
                .iter()
                .all(|o| o.kind == OperationKind::Card && o.card.is_none())
            && self
                .field(|o| o.original_amount.as_ref())
                .is_some_and(|amount| new.field(|o| o.original_amount.as_ref()) == Some(amount))
    }

    fn add(&mut self, op: &'a Operation, time: DateTime<FixedOffset>) -> Result<(), BuildError> {
        let extended = op.processed_at.is_some();
        let (same, other) = if extended {
            (&mut self.extended, &self.classic)
        } else {
            (&mut self.classic, &self.extended)
        };
        // На пересечениях двух форм наблюдалось расхождение до 6 секунд.
        // Внутри одной формы требуем точного совпадения, без накопления сдвига.
        if self.amount != op.amount
            || self.time.offset() != time.offset()
            || same.first().is_some_and(|p| p.time != op.time)
            || other
                .first()
                .is_some_and(|p| (p.time - op.time).abs() > TimeDelta::seconds(6))
        {
            return Err(BuildError::ConflictingEntry);
        }
        if extended {
            self.time = time;
        }
        same.push(op);
        Ok(())
    }

    // Для каждого поля предпочитаем расширенную форму, а пропуски заполняем
    // из старой. Противоречие внутри одной формы не зависит от порядка файлов.
    fn field<T: Eq>(&self, get: impl Fn(&'a Operation) -> Option<T>) -> Option<T> {
        for rows in [&self.extended, &self.classic] {
            let mut values = rows.iter().copied().filter_map(&get);
            if let Some(value) = values.next() {
                return values.all(|v| v == value).then_some(value);
            }
        }
        None
    }

    fn operation(&self, account: &str, document: &str) -> BankOperation {
        let mut row = BankOperation::new(
            "OZON-BANK".into(),
            account.into(),
            document.into(),
            self.time,
            rubles(self.amount),
        );
        row.description = self
            .field(|o| (!o.description.is_empty()).then_some(&o.description))
            .cloned();
        // Явный тип из классической выписки точнее предположения по имени магазина.
        row.kind = self
            .field(|o| {
                let inferred =
                    o.processed_at.is_some() && o.kind == OperationKind::Card && o.card.is_none();
                (o.kind != OperationKind::Other && !inferred).then_some(o.kind)
            })
            .or_else(|| self.field(|o| (o.kind != OperationKind::Other).then_some(o.kind)));
        row.original_amount = self
            .field(|o| o.original_amount.as_ref())
            .map(|(minor, unit)| Money {
                minor: *minor,
                currency: match unit.as_str() {
                    "₽" => "RUB",
                    "$" => "USD",
                    "€" => "EUR",
                    code => code,
                }
                .into(),
            });
        let processed = self.field(|o| o.processed_at);
        row.posted_on = processed.map(|t| t.date());
        row.posted_time = processed.map(|t| t.time());
        row.balance_after = self.field(|o| o.balance_after).map(rubles);
        row.purchased_at = self.field(|o| o.purchased_at);
        row.accrual_period = self.field(|o| o.accrual_period);
        row.merchant = self.field(|o| o.merchant.as_ref()).cloned();
        row.card = self.field(|o| o.card.as_ref()).cloned();
        row.counterparty = self.field(|o| o.counterparty.as_ref()).cloned();
        row.reference = self.field(|o| o.reference.as_ref()).cloned();
        row.channel = self.field(|o| o.channel.as_ref()).cloned();
        row
    }
}

fn rubles(minor: i64) -> Money {
    Money {
        minor,
        currency: "RUB".into(),
    }
}
