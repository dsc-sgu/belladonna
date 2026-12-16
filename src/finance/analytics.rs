use super::{
    AssetId, BankId, Category, Decimal, Error, Mcc, OperationId, ReceiptId, Result, Store,
    decimal::{self, PRECISION},
};
use chrono::{DateTime, FixedOffset, NaiveDate};
use serde::{Deserialize, Serialize};

/// Обе даты включены. Используется календарный день в исходном смещении операции.
#[derive(Debug, Clone, Copy)]
pub struct Period {
    from: NaiveDate,
    to: NaiveDate,
}

impl Period {
    /// # Errors
    /// Конец периода раньше начала.
    pub fn new(from: NaiveDate, to: NaiveDate) -> Result<Self> {
        if from > to {
            return Err(Error::Invalid("Дата начала периода позже даты окончания"));
        }
        Ok(Self { from, to })
    }

    pub(super) fn dates(self) -> [String; 2] {
        [self.from.to_string(), self.to.to_string()]
    }
}

#[derive(Debug, Serialize)]
pub struct MccSummary {
    pub currency: AssetId,
    pub mcc: Option<Mcc>,
    pub purchases: i64,
    pub spent: Decimal,
    pub share_percent: Decimal,
}

#[derive(Debug, Serialize)]
pub struct Purchase {
    pub id: OperationId,
    pub occurred_at: DateTime<FixedOffset>,
    pub bank_id: Option<BankId>,
    pub description: Option<String>,
    pub category: Option<Category>,
    pub mcc: Option<Mcc>,
    pub currency: AssetId,
    pub amount: Decimal,
    pub has_receipt: bool,
    pub receipts: Vec<ReceiptLink>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReceiptLink {
    pub receipt_id: ReceiptId,
    pub prepayment_id: Option<ReceiptId>,
    pub refund_receipt_id: Option<ReceiptId>,
    pub refund_operation_id: Option<OperationId>,
    /// Время кассы минус банковское время, в целых секундах.
    pub delta_seconds: i64,
}

#[derive(Debug, Serialize)]
pub struct CashFlow {
    pub currency: AssetId,
    pub income: Decimal,
    pub purchases: Decimal,
    pub refunds: Decimal,
    pub fees: Decimal,
    pub taxes: Decimal,
    pub expenses: Decimal,
    pub savings: Decimal,
    pub savings_rate_percent: Option<Decimal>,
    pub transfers_in: Decimal,
    pub transfers_out: Decimal,
    pub unclassified_out: Decimal,
}

// Округление только у процентов, денежные итоги считаются в DECIMAL.
fn percent(part: Decimal, total: Decimal) -> Result<Decimal> {
    part.checked_div(total)
        .and_then(|ratio| ratio.checked_mul(Decimal::ONE_HUNDRED))
        .map(|p| p.round_dp(2))
        .ok_or(PRECISION)
}

impl Store {
    /// Разбивка основных списаний покупок, включая отдельную группу без MCC.
    ///
    /// # Errors
    /// Ошибка чтения снимка или переполнение суммы.
    pub fn by_mcc(&self, period: Period) -> Result<Vec<MccSummary>> {
        let db = self.connection()?;
        let mut query = db.prepare(
            "SELECT currency, mcc, count(*), sum(amount)::VARCHAR,
                sum(sum(amount)) OVER (PARTITION BY currency)::VARCHAR
            FROM purchase_debits WHERE local_date BETWEEN $1::DATE AND $2::DATE
            GROUP BY currency, mcc ORDER BY currency, sum(amount) DESC, mcc",
        )?;
        let mut rows = query.query(period.dates())?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let spent = decimal::from_sql(&row.get::<_, String>(3)?)?;
            let total = decimal::from_sql(&row.get::<_, String>(4)?)?;
            result.push(MccSummary {
                currency: row.get::<_, String>(0)?.into(),
                mcc: row.get::<_, Option<String>>(1)?.map(Mcc::from),
                purchases: row.get(2)?,
                spent,
                share_percent: percent(spent, total)?,
            });
        }
        Ok(result)
    }

    /// Одна строка на покупку, не на позицию чека. `None` — только покупки без кода.
    ///
    /// # Errors
    /// Некорректный MCC, ошибка чтения снимка или преобразования данных.
    pub fn purchases_by_mcc(&self, period: Period, mcc: Option<&Mcc>) -> Result<Vec<Purchase>> {
        if mcc.is_some_and(|code| !code.is_valid()) {
            return Err(Error::Invalid("MCC должен состоять из четырёх цифр"));
        }
        let db = self.connection()?;
        let mut query = db.prepare(
            "SELECT operation_id, epoch_us(occurred_at), offset_seconds,
                bank_id, description, category, currency, amount::VARCHAR,
                coalesce(links, '[]')
            FROM purchase_debits LEFT JOIN (
                SELECT operation_id, to_json(list(struct_pack(receipt_id, prepayment_id,
                    refund_receipt_id, refund_operation_id, delta_seconds)
                    ORDER BY delta_seconds, receipt_id))::VARCHAR AS links
                FROM purchase_receipts GROUP BY operation_id
            ) USING (operation_id)
            WHERE local_date BETWEEN $1::DATE AND $2::DATE
            AND mcc IS NOT DISTINCT FROM $3::VARCHAR ORDER BY occurred_at, operation_id",
        )?;
        let [from, to] = period.dates();
        let mut rows = query.query(duckdb::params![from, to, mcc.map(Mcc::as_str)])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let offset = FixedOffset::east_opt(row.get(2)?)
                .ok_or(Error::Invalid("Некорректное смещение операции"))?;
            let occurred_at = DateTime::from_timestamp_micros(row.get(1)?)
                .ok_or(Error::Invalid("Дата операции вне диапазона"))?
                .with_timezone(&offset);
            let receipts: Vec<ReceiptLink> = serde_json::from_str(&row.get::<_, String>(8)?)?;
            result.push(Purchase {
                id: row.get::<_, String>(0)?.into(),
                occurred_at,
                bank_id: row.get::<_, Option<String>>(3)?.map(BankId::from),
                description: row.get(4)?,
                category: row.get::<_, Option<String>>(5)?.map(Category::from),
                mcc: mcc.cloned(),
                currency: row.get::<_, String>(6)?.into(),
                amount: decimal::from_sql(&row.get::<_, String>(7)?)?,
                has_receipt: !receipts.is_empty(),
                receipts,
            });
        }
        Ok(result)
    }

    /// Доходы и расходы по валютам. Переводы и обмен активов не считаются потреблением.
    ///
    /// # Errors
    /// Ошибка чтения снимка или переполнение суммы.
    pub fn cashflow(&self, period: Period) -> Result<Vec<CashFlow>> {
        let db = self.connection()?;
        let mut query = db.prepare(include_str!("cashflow.sql"))?;
        let mut rows = query.query(period.dates())?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let amount = |index: usize| decimal::from_sql(&row.get::<_, String>(index)?);
            let income = amount(1)?;
            let savings = amount(7)?;
            let savings_rate_percent = (income > Decimal::ZERO)
                .then(|| percent(savings, income))
                .transpose()?;
            result.push(CashFlow {
                currency: row.get::<_, String>(0)?.into(),
                income,
                purchases: amount(2)?,
                refunds: amount(3)?,
                fees: amount(4)?,
                taxes: amount(5)?,
                expenses: amount(6)?,
                savings,
                savings_rate_percent,
                transfers_in: amount(8)?,
                transfers_out: amount(9)?,
                unclassified_out: amount(10)?,
            });
        }
        Ok(result)
    }
}
