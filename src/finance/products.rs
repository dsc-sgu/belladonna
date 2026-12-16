use super::{AssetId, Decimal, Period, Result, Store, decimal};
pub use product_matcher::ProductKey;
use serde::Serialize;
use std::collections::BTreeMap;

/// Если ключ не найден, объединяем только одинаковые исходные названия.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductGroup {
    Matched(ProductKey),
    Unrecognized(Option<String>),
}

#[derive(Debug, Serialize)]
pub struct ProductSummary {
    pub currency: AssetId,
    pub group: ProductGroup,
    /// Количество позиций в чеках, а не упаковок или единиц веса.
    pub lines: i64,
    pub spent: Decimal,
}

impl Store {
    /// Расходы по видам товаров до возвратов. Только сверенные позиции чеков,
    /// без расчётных покупок по MCC. Дата — день банковского списания.
    ///
    /// # Errors
    /// Ошибка чтения снимка или переполнение суммы.
    pub fn by_product(&self, period: Period) -> Result<Vec<ProductSummary>> {
        let db = self.connection()?;
        // Группируем в DuckDB до распознавания: повторяющиеся строки ищем один раз.
        let mut query = db.prepare(
            "SELECT currency, title, count(*), sum(amount)::VARCHAR
             FROM purchases SEMI JOIN (
                 SELECT operation_id FROM purchase_debits
                 WHERE local_date BETWEEN $1::DATE AND $2::DATE
             ) USING (operation_id)
             WHERE source = 'receipt' GROUP BY currency, title",
        )?;
        let mut rows = query.query(period.dates())?;
        let mut totals = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let currency = AssetId::from(row.get::<_, String>(0)?);
            let title: Option<String> = row.get(1)?;
            let group = title
                .as_deref()
                .and_then(product_matcher::identify)
                .map_or_else(|| ProductGroup::Unrecognized(title), ProductGroup::Matched);
            let (lines, spent) = totals
                .entry((currency, group))
                .or_insert((0_i64, Decimal::ZERO));
            *lines += row.get::<_, i64>(2)?;
            let amount = decimal::from_sql(&row.get::<_, String>(3)?)?;
            *spent = spent.checked_add(amount).ok_or(decimal::PRECISION)?;
        }
        let mut result: Vec<_> = totals
            .into_iter()
            .map(|((currency, group), (lines, spent))| ProductSummary {
                currency,
                group,
                lines,
                spent,
            })
            .collect();
        result.sort_by(|a, b| a.currency.cmp(&b.currency).then(b.spent.cmp(&a.spent)));
        Ok(result)
    }
}
