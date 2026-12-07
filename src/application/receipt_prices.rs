use super::Application;
use crate::storage::sqlite::SqliteStore;
use crate::{Error, Result};
use chrono::NaiveDate;
use serde::Serialize;
use std::{path::Path, str::FromStr};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReceiptQuantityUnit {
    Piece,
    G,
    Kg,
    Ml,
    L,
}

impl FromStr for ReceiptQuantityUnit {
    type Err = Error;

    fn from_str(unit: &str) -> Result<Self> {
        match unit {
            "piece" => Ok(Self::Piece),
            "g" => Ok(Self::G),
            "kg" => Ok(Self::Kg),
            "ml" => Ok(Self::Ml),
            "l" => Ok(Self::L),
            _ => Err(Error::Invalid("Укажите единицу: piece, g, kg, ml или l")),
        }
    }
}

impl ReceiptQuantityUnit {
    fn conversion(self) -> (&'static str, f64) {
        match self {
            Self::Piece => ("piece", 1.0),
            Self::G => ("kg", 1000.0),
            Self::Kg => ("kg", 1.0),
            Self::Ml => ("l", 1000.0),
            Self::L => ("l", 1.0),
        }
    }
}

pub struct ReceiptPriceRequest {
    pub product: String,
    pub quantity_unit: ReceiptQuantityUnit,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub baseline: Option<(NaiveDate, NaiveDate)>,
}

#[derive(Serialize)]
pub struct ReceiptPriceHistory {
    pub product: String,
    pub input_unit: ReceiptQuantityUnit,
    pub unit: &'static str,
    pub currency_code: &'static str,
    pub period: ReceiptPricePeriod,
    pub baseline: Option<ReceiptPricePeriod>,
    pub change_percent: Option<f64>,
}

#[derive(Serialize)]
pub struct ReceiptPricePeriod {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub coverage: ReceiptPriceCoverage,
    pub median_price_minor_per_unit: Option<f64>,
    pub observations: Vec<ReceiptPriceObservation>,
}

#[derive(Serialize)]
pub struct ReceiptPriceCoverage {
    pub candidate_lines: usize,
    pub observed_lines: usize,
    pub candidate_amount_minor: i64,
    pub observed_amount_minor: i64,
}

#[derive(Serialize)]
pub struct ReceiptPriceObservation {
    pub receipt_id: String,
    pub position: i64,
    pub occurred_at: String,
    pub amount_minor: i64,
    pub quantity: f64,
    pub price_minor_per_unit: f64,
}

#[derive(sqlx::FromRow)]
pub(crate) struct ReceiptPriceRow {
    pub(crate) receipt_id: String,
    pub(crate) position: i64,
    pub(crate) occurred_at: String,
    pub(crate) amount_minor: i64,
    pub(crate) quantity_decimal: Option<String>,
    pub(crate) reconciled: bool,
    pub(crate) in_baseline: bool,
}

impl Application {
    /// Читает цены по позициям с одним названием в существующей базе.
    ///
    /// # Errors
    /// Возвращает ошибку для пустого названия, неверных границ периодов
    /// или если не удалось прочитать данные и составить отчёт.
    pub async fn receipt_price_history(
        directory: &Path,
        request: ReceiptPriceRequest,
    ) -> Result<ReceiptPriceHistory> {
        let ReceiptPriceRequest {
            product,
            quantity_unit,
            from,
            to,
            baseline,
        } = request;
        if product.trim().is_empty() || product == "Позиция без названия" {
            return Err(Error::Invalid("Укажите точное название позиции чека"));
        }
        if from > to {
            return Err(Error::Invalid(
                "Начало периода не может быть позже его окончания",
            ));
        }
        if baseline.is_some_and(|(start, end)| start > end || end >= from) {
            return Err(Error::Invalid(
                "Проверьте границы: базовый период должен закончиться до начала основного",
            ));
        }
        let baseline_bounds = baseline.map(|(start, end)| (start.to_string(), end.to_string()));
        let rows = SqliteStore::open_read_only(directory)
            .await?
            .receipt_price_rows(
                &product,
                &from.to_string(),
                &to.to_string(),
                baseline_bounds
                    .as_ref()
                    .map(|(start, end)| (start.as_str(), end.as_str())),
            )
            .await?;
        let (baseline_rows, rows) = rows.into_iter().partition(|row| row.in_baseline);
        let (unit, divisor) = quantity_unit.conversion();
        let period = period_report((from, to), rows, divisor)?;
        let baseline = baseline
            .map(|dates| period_report(dates, baseline_rows, divisor))
            .transpose()?;
        let change_percent = period
            .median_price_minor_per_unit
            .zip(
                baseline
                    .as_ref()
                    .and_then(|period| period.median_price_minor_per_unit),
            )
            .and_then(|(price, base)| {
                let change = (price / base - 1.0) * 100.0;
                (base > 0.0 && change.is_finite()).then_some(change)
            });
        Ok(ReceiptPriceHistory {
            product,
            input_unit: quantity_unit,
            unit,
            currency_code: "RUB",
            period,
            baseline,
            change_percent,
        })
    }
}

fn period_report(
    (from, to): (NaiveDate, NaiveDate),
    rows: Vec<ReceiptPriceRow>,
    divisor: f64,
) -> Result<ReceiptPricePeriod> {
    let candidate_lines = rows.len();
    let mut candidate_amount_minor = 0_i64;
    let mut observed_amount_minor = 0_i64;
    let mut observations = Vec::new();
    for row in rows {
        candidate_amount_minor =
            candidate_amount_minor
                .checked_add(row.amount_minor)
                .ok_or(Error::Invalid(
                    "Сумма позиций чека слишком велика для отчёта",
                ))?;
        if let Some(observation) = observation(row, divisor) {
            observed_amount_minor += observation.amount_minor;
            observations.push(observation);
        }
    }
    let median_price_minor_per_unit = median(&observations);
    Ok(ReceiptPricePeriod {
        from,
        to,
        coverage: ReceiptPriceCoverage {
            candidate_lines,
            observed_lines: observations.len(),
            candidate_amount_minor,
            observed_amount_minor,
        },
        median_price_minor_per_unit,
        observations,
    })
}

// Unit prices can have fractions of a kopeck; the original amount stays integer.
#[allow(clippy::cast_precision_loss)]
fn observation(row: ReceiptPriceRow, divisor: f64) -> Option<ReceiptPriceObservation> {
    if !row.reconciled {
        return None;
    }
    let quantity = row.quantity_decimal?.parse::<f64>().ok()? / divisor;
    if quantity <= 0.0 || !quantity.is_finite() {
        return None;
    }
    let price_minor_per_unit = row.amount_minor as f64 / quantity;
    price_minor_per_unit
        .is_finite()
        .then_some(ReceiptPriceObservation {
            receipt_id: row.receipt_id,
            position: row.position,
            occurred_at: row.occurred_at,
            amount_minor: row.amount_minor,
            quantity,
            price_minor_per_unit,
        })
}

fn median(observations: &[ReceiptPriceObservation]) -> Option<f64> {
    let mut prices: Vec<_> = observations
        .iter()
        .map(|row| row.price_minor_per_unit)
        .collect();
    prices.sort_unstable_by(f64::total_cmp);
    let upper = prices.len() / 2;
    let price = *prices.get(upper)?;
    if prices.len().is_multiple_of(2) {
        Some(f64::midpoint(prices[upper - 1], price))
    } else {
        Some(price)
    }
}

#[cfg(test)]
mod tests {
    use super::{ReceiptPriceRow, ReceiptQuantityUnit, observation};

    fn row(quantity: Option<&str>, amount_minor: i64) -> ReceiptPriceRow {
        ReceiptPriceRow {
            receipt_id: "synthetic".into(),
            position: 1,
            occurred_at: "2026-01-01T12:00:00".into(),
            amount_minor,
            quantity_decimal: quantity.map(str::to_owned),
            reconciled: true,
            in_baseline: false,
        }
    }

    #[test]
    fn milliliters_and_fractional_liters_give_the_same_unit_price() {
        let (_, ml) = ReceiptQuantityUnit::Ml.conversion();
        let (_, l) = ReceiptQuantityUnit::L.conversion();
        let ml = observation(row(Some("250"), 101), ml).unwrap();
        let l = observation(row(Some("0.25"), 101), l).unwrap();
        assert!((ml.price_minor_per_unit - l.price_minor_per_unit).abs() < f64::EPSILON);
        assert!((l.price_minor_per_unit - 404.0).abs() < f64::EPSILON);
    }

    #[test]
    fn rejects_invalid_quantities_but_keeps_fully_discounted_lines() {
        for quantity in [
            None,
            Some("0"),
            Some("-1"),
            Some("inf"),
            Some("NaN"),
            Some("x"),
        ] {
            assert!(observation(row(quantity, 100), 1.0).is_none());
        }
        let free = observation(row(Some("1"), 0), 1.0).unwrap();
        assert!(free.price_minor_per_unit.abs() < f64::EPSILON);
    }
}
