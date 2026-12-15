use super::{Decimal, Error, Result};
use serde::{Deserialize, Deserializer};

// Не принимаем числа JSON: промежуточная обработка могла округлить их до f64.
pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Decimal, D::Error> {
    let text = String::deserialize(input)?;
    Decimal::from_str_exact(&text).map_err(serde::de::Error::custom)
}

pub(super) const PRECISION: Error =
    Error::Invalid("Сумма или количество не представимы точно в Decimal");

// DuckDB возвращает DECIMAL(38,18) с нулями справа; не расходуем на них точность Decimal.
pub(super) fn from_sql(s: &str) -> Result<Decimal> {
    let text = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    };
    Decimal::from_str_exact(text).map_err(|_| PRECISION)
}

// DECIMAL(38,18): не допускаем ни переполнения, ни округления при записи.
pub(super) fn fits(value: Decimal) -> bool {
    value.scale() <= 18 && value.abs() < Decimal::from(10_u128.pow(20))
}
