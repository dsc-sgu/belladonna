use super::{
    AccountId, AssetId, Decimal, Error, Result, Store,
    decimal::{PRECISION, from_sql},
};
use chrono::{DateTime, FixedOffset, Utc};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Position {
    pub account_id: AccountId,
    pub asset_id: AssetId,
    pub quantity: Decimal,
    pub price: Option<Decimal>,
    pub quoted_at: Option<DateTime<Utc>>,
    pub value: Option<Decimal>,
}

#[derive(Debug, Serialize)]
pub struct Valuation {
    pub at: DateTime<FixedOffset>,
    pub currency: AssetId,
    pub positions: Vec<Position>,
    /// Нет итога, если хотя бы одну ненулевую позицию нельзя оценить.
    pub total: Option<Decimal>,
}

impl Store {
    /// Остатки по счетам и стоимость по последним прямым котировкам не позже `at`.
    /// Без даты берётся текущий момент. Начальные остатки должны присутствовать в истории.
    ///
    /// # Errors
    /// Ошибка чтения снимка или результат не представим без округления.
    pub fn positions(
        &self,
        currency: impl Into<AssetId>,
        at: Option<DateTime<FixedOffset>>,
    ) -> Result<Valuation> {
        let currency = currency.into();
        if currency.as_str().trim().is_empty() {
            return Err(Error::Invalid("Не указана валюта оценки"));
        }
        let at = at.unwrap_or_else(|| Utc::now().fixed_offset());
        let db = self.connection()?;
        let mut query = db.prepare(include_str!("positions.sql"))?;
        let mut rows = query.query([currency.as_str(), &at.to_rfc3339()])?;
        let mut positions = Vec::new();
        let mut total = Some(Decimal::ZERO);
        while let Some(row) = rows.next()? {
            let quantity = from_sql(&row.get::<_, String>(2)?)?;
            let price = row
                .get::<_, Option<String>>(3)?
                .as_deref()
                .map(from_sql)
                .transpose()?;
            let quoted_at = row
                .get::<_, Option<i64>>(4)?
                .map(|us| {
                    DateTime::from_timestamp_micros(us)
                        .ok_or(Error::Invalid("Дата котировки вне диапазона"))
                })
                .transpose()?;
            let value = price.map(|p| product(quantity, p)).transpose()?;
            total = match (total, value) {
                (Some(acc), Some(v)) => Some(add(acc, v)?),
                _ => None,
            };
            positions.push(Position {
                account_id: row.get::<_, String>(0)?.into(),
                asset_id: row.get::<_, String>(1)?.into(),
                quantity,
                price,
                quoted_at,
                value,
            });
        }
        Ok(Valuation {
            at,
            currency,
            positions,
            total,
        })
    }
}

// checked_mul и checked_add могут уменьшить scale с округлением. Для оценки
// сначала считаем целые коэффициенты, не отбрасывая значащие цифры.
fn product(a: Decimal, b: Decimal) -> Result<Decimal> {
    let mut n = a.mantissa().checked_mul(b.mantissa()).ok_or(PRECISION)?;
    let mut scale = a.scale() + b.scale();
    while scale > 0 && n % 10 == 0 {
        n /= 10;
        scale -= 1;
    }
    Decimal::try_from_i128_with_scale(n, scale).map_err(|_| PRECISION)
}

fn add(a: Decimal, b: Decimal) -> Result<Decimal> {
    let scale = a.scale().max(b.scale());
    let units = |v: Decimal| {
        v.mantissa()
            .checked_mul(10_i128.pow(scale - v.scale()))
            .ok_or(PRECISION)
    };
    let sum = units(a)?.checked_add(units(b)?).ok_or(PRECISION)?;
    Decimal::try_from_i128_with_scale(sum, scale).map_err(|_| PRECISION)
}
