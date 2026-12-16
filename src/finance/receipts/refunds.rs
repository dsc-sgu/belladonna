use super::{
    Decimal, Operation, OperationId, OperationKind, PAYMENT_HORIZON, PAYMENT_WINDOW, PaymentHint,
    PaymentIndex, Receipt,
};
use std::collections::{BTreeMap, BTreeSet};

// Порядок строк и способ расчёта могут меняться. Повторы товаров значимы.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Line<'a> {
    title: &'a str,
    supplier: Option<&'a str>,
    gtin: Option<&'a str>,
    quantity: Decimal,
    price: Decimal,
    amount: Decimal,
}

impl Receipt {
    fn refund_lines(&self) -> Option<Vec<Line<'_>>> {
        if self.total <= Decimal::ZERO
            || self.correction_type.is_some()
            || self.occurred_at.is_none()
            || !self.items_total_matches()
        {
            return None;
        }
        let mut lines = Vec::with_capacity(self.items.len());
        for i in &self.items {
            lines.push(Line {
                title: i
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?,
                supplier: i.supplier_inn.as_deref(),
                gtin: i.gtin.as_deref(),
                quantity: i.quantity,
                price: i.unit_price,
                amount: i.amount,
            });
        }
        lines.sort_unstable();
        Some(lines)
    }

    fn noncash_refund(&self) -> bool {
        let electronic = self.electronic_amount.unwrap_or_default();
        let advance = self.advance_amount.unwrap_or_default();
        ((electronic == self.total && advance.is_zero())
            || (advance == self.total && electronic.is_zero()))
            && [self.cash_amount, self.credit_amount, self.other_amount]
                .into_iter()
                .flatten()
                .all(|v| v.is_zero())
    }
}

fn pairs(receipts: &[Receipt]) -> Vec<(usize, usize)> {
    // Закрытая предоплата не конкурирует с окончательным чеком той же покупки.
    let closed: BTreeSet<_> = receipts
        .iter()
        .filter_map(|r| r.prepayment_id.as_ref())
        .collect();
    let mut groups = BTreeMap::new();
    for (i, r) in receipts.iter().enumerate() {
        if matches!(r.operation_type, 1 | 2)
            && !closed.contains(&r.id)
            && let Some(seller) = r.seller()
            && let Some(lines) = r.refund_lines()
        {
            groups
                .entry((seller, r.total, lines))
                .or_insert_with(Vec::new)
                .push(i);
        }
    }
    let mut matches = Vec::new();
    for group in groups.values() {
        let mut returns = group
            .iter()
            .copied()
            .filter(|&i| receipts[i].operation_type == 2);
        let Some(i) = returns.next() else { continue };
        if returns.next().is_some() {
            continue;
        }
        let mut purchases = group
            .iter()
            .copied()
            .filter(|&j| receipts[j].occurred_at < receipts[i].occurred_at);
        if let Some(j) = purchases.next()
            && purchases.next().is_none()
        {
            matches.push((i, j));
        }
    }
    matches
}

// Погашение долга по карте может быть как возвратом, так и пополнением
// со своего счёта. При встречном списании не меняем тип зачисления.
fn has_counter_debit(credit: &Operation, amount: Decimal, operations: &[Operation]) -> bool {
    operations.iter().any(|op| {
        (op.occurred_at - credit.occurred_at).abs() <= PAYMENT_HORIZON
            && op.movements.iter().any(|m| {
                m.kind == super::MovementKind::Principal
                    && m.asset_id.as_str() == "RUB"
                    && m.quantity == -amount
                    && !credit
                        .movements
                        .iter()
                        .any(|c| c.account_id == m.account_id)
            })
    })
}

fn credit_links(
    receipts: &[Receipt],
    operations: &[Operation],
    hints: &BTreeMap<OperationId, PaymentHint>,
    matches: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let mut returns = PaymentIndex::default();
    for (i, r) in receipts.iter().enumerate() {
        if r.operation_type == 2
            && let Some(time) = r.occurred_at
        {
            returns.insert(r.total, time, i);
        }
    }
    let mut credits = BTreeMap::<_, PaymentIndex>::new();
    let mut purchases = BTreeMap::new();
    for (j, op) in operations.iter().enumerate() {
        let Some(leg) = op.principal().filter(|leg| leg.asset_id.as_str() == "RUB") else {
            continue;
        };
        if leg.quantity > Decimal::ZERO {
            credits
                .entry(&leg.account_id)
                .or_default()
                .insert(leg.quantity, op.occurred_at, j);
        } else if op.kind == OperationKind::Purchase {
            purchases.insert(&op.id, (&leg.account_id, op.occurred_at));
        }
    }
    matches
        .iter()
        .filter_map(|&(i, original)| {
            let r = &receipts[i];
            if !r.noncash_refund() {
                return None;
            }
            let time = r.occurred_at?;
            let id = receipts[original].operation_id.as_ref()?;
            let &(account, paid) = purchases.get(id)?;
            let j = credits.get(account)?.unique_within_day(r.total, time)?;
            let op = &operations[j];
            if op.occurred_at <= paid
                || returns.unique_within_day(r.total, op.occurred_at) != Some(i)
            {
                return None;
            }
            match op.kind {
                OperationKind::Refund => Some((i, j)),
                OperationKind::Income
                    if matches!(hints.get(&op.id), Some(PaymentHint::PossibleRefund))
                        && (op.occurred_at - time).abs() <= PAYMENT_WINDOW
                        && !has_counter_debit(op, r.total, operations) =>
                {
                    Some((i, j))
                }
                _ => None,
            }
        })
        .collect()
}

pub(super) fn attach(
    receipts: &mut [Receipt],
    operations: &mut [Operation],
    hints: &BTreeMap<OperationId, PaymentHint>,
) {
    if !receipts.iter().any(|r| r.operation_type == 2) {
        return;
    }
    let matches = pairs(receipts);
    if matches.is_empty() {
        return;
    }
    for &(i, original) in &matches {
        receipts[i].refund_of_id = Some(receipts[original].id.clone());
    }
    for (i, j) in credit_links(receipts, operations, hints, &matches) {
        operations[j].kind = OperationKind::Refund;
        receipts[i].operation_id = Some(operations[j].id.clone());
    }
}
