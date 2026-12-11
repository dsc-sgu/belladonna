use super::Entry;
use crate::Operation;
use chrono::Timelike;
use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq)]
pub enum CsvMatch {
    NotFound,
    Unique(usize),
    Ambiguous(Vec<usize>),
}
/// Кандидаты в пределах явно выбранного CSV-счёта. Не создаёт новых расходов.
/// Даже единственный CSV-кандидат неоднозначен, если он подходит нескольким PDF-строкам.
#[must_use]
pub fn match_csv(rows: &[Entry], csv: &[Operation], account: &str) -> Vec<CsvMatch> {
    let mut index = HashMap::new();
    for (i, op) in csv
        .iter()
        .enumerate()
        .filter(|(_, op)| op.account == account && matches!(op.status.as_str(), "OK" | "Ок"))
    {
        index
            .entry((op.time.date(), op.amount.currency.as_str(), op.amount.minor))
            .or_insert_with(Vec::new)
            .push(i);
    }
    let mut counts = vec![0usize; csv.len()];
    let candidates: Vec<Vec<_>> = rows
        .iter()
        .map(|row| {
            index
                .get(&(row.date, row.amount.currency.as_str(), row.amount.minor))
                .into_iter()
                .flatten()
                .copied()
                .filter(|&i| {
                    let op = &csv[i];
                    row.time.is_none_or(|t| {
                        t.hour() == op.time.hour() && t.minute() == op.time.minute()
                    }) && match (row.card.as_deref(), op.card.as_deref()) {
                        (Some(a), Some(b)) => a.chars().rev().take(4).eq(b.chars().rev().take(4)),
                        _ => true,
                    } && op
                        .original_amount
                        .as_ref()
                        .is_none_or(|v| *v == row.original)
                })
                .inspect(|&i| counts[i] += 1)
                .collect()
        })
        .collect();
    candidates
        .into_iter()
        .map(|v| match v.as_slice() {
            [] => CsvMatch::NotFound,
            [i] if counts[*i] == 1 => CsvMatch::Unique(*i),
            _ => CsvMatch::Ambiguous(v),
        })
        .collect()
}
