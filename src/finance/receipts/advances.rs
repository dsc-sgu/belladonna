use super::{Decimal, Operation, OperationId, PAYMENT_HORIZON, PaymentHint, PaymentIndex, Receipt};
use chrono::{DateTime, FixedOffset, TimeDelta};
use std::collections::{BTreeMap, BTreeSet};

const MAX_WAIT: TimeDelta = TimeDelta::days(30);

impl Receipt {
    fn items_total_matches(&self) -> bool {
        self.items.iter().all(|i| i.amount >= Decimal::ZERO)
            && self
                .items
                .iter()
                .try_fold(Decimal::ZERO, |sum, i| sum.checked_add(i.amount))
                == Some(self.total)
    }

    fn prepayment_time(&self) -> Option<DateTime<FixedOffset>> {
        // ФФД: полная предоплата, частичная предоплата или аванс.
        if self.electronic_amount != Some(self.total)
            || !self.items_total_matches()
            || !self
                .items
                .iter()
                .all(|i| matches!(i.payment_type_code, Some(1..=3)))
        {
            return None;
        }
        self.payment_time()
    }

    fn settlement_time(&self) -> Option<DateTime<FixedOffset>> {
        if self.operation_type != 1
            || self.total <= Decimal::ZERO
            || self.advance_amount != Some(self.total)
            || [
                self.electronic_amount,
                self.cash_amount,
                self.credit_amount,
                self.other_amount,
            ]
            .into_iter()
            .flatten()
            .any(|amount| !amount.is_zero())
            || self.items.is_empty()
            || self.items.iter().any(|i| i.payment_type_code != Some(4))
            || !self.items_total_matches()
        {
            return None;
        }
        self.occurred_at
    }

    // После выдачи у услуги может поменяться название, а у товара — фискальный тип.
    fn same_order(&self, prepayment: &Self) -> bool {
        // ФФД 3: до полного расчёта состав покупки ещё не определён.
        if prepayment
            .items
            .iter()
            .all(|i| i.payment_type_code == Some(3))
        {
            return true;
        }
        self.item_keys() == prepayment.item_keys()
            && self.items.iter().any(|item| {
                item.title
                    .as_deref()
                    .is_some_and(|title| !title.trim().is_empty())
                    && prepayment.items.iter().any(|candidate| {
                        candidate.title == item.title
                            && candidate.amount == item.amount
                            && candidate.supplier_inn == item.supplier_inn
                    })
            })
    }

    fn item_keys(&self) -> Vec<(Decimal, Decimal, Option<&str>)> {
        let mut keys: Vec<_> = self
            .items
            .iter()
            .map(|i| (i.amount, i.quantity, i.supplier_inn.as_deref()))
            .collect();
        keys.sort_unstable();
        keys
    }
}

fn pairs(receipts: &[Receipt]) -> (Vec<(usize, usize)>, PaymentIndex) {
    let mut payments = BTreeMap::<&str, PaymentIndex>::new();
    let mut settlements = BTreeMap::<&str, PaymentIndex>::new();
    for (i, r) in receipts.iter().enumerate() {
        let Some(seller) = r.seller() else { continue };
        if let Some(time) = r.prepayment_time() {
            payments.entry(seller).or_default().insert(r.total, time, i);
        } else if let Some(time) = r.settlement_time() {
            settlements
                .entry(seller)
                .or_default()
                .insert(r.total, time, i);
        }
    }
    let mut matches = Vec::new();
    let mut pickups = PaymentIndex::default();
    for (i, r) in receipts.iter().enumerate() {
        let (Some(time), Some(seller)) = (r.settlement_time(), r.seller()) else {
            continue;
        };
        let Some(from) = time.checked_sub_signed(MAX_WAIT) else {
            continue;
        };
        // Даже спорная предоплата исключает повторную привязку при выдаче.
        let previous = payments.get(seller).filter(|index| {
            index
                .by_amount
                .get(&r.total)
                .is_some_and(|times| times.range(from..=time).next().is_some())
        });
        let Some(previous) = previous else {
            pickups.insert(r.total, time, i);
            continue;
        };
        // Сначала проверяем уникальность с обеих сторон. Одинаковая минута допустима.
        if let Some(j) = previous.unique(r.total, from, time)
            && let Some(paid) = receipts[j].occurred_at
            && let Some(until) = paid.checked_add_signed(MAX_WAIT)
            && settlements[seller].unique(r.total, paid, until) == Some(i)
            && r.same_order(&receipts[j])
        {
            matches.push((i, j));
        }
    }
    (matches, pickups)
}

// Название или домен должны совпасть целиком. В свободном описании ищем
// самостоятельное слово, а не подстроку другого магазина или домена.
fn merchant_matches(receipt: &Receipt, merchant: Option<&str>, description: Option<&str>) -> bool {
    let Some(source) = merchant.or(description) else {
        return false;
    };
    let source = normalize(source);
    if source.is_empty() {
        return false;
    }
    let place = normalize(receipt.retail_place.as_deref().unwrap_or_default());
    if source == place
        || receipt
            .seller_name
            .as_deref()
            .is_some_and(|name| normalize(name) == source)
    {
        return true;
    }
    let Some((brand, suffix)) = place.split_once('.') else {
        return false;
    };
    if brand.is_empty() || suffix.is_empty() || !suffix.chars().all(char::is_alphabetic) {
        return false;
    }
    source == brand
        || (merchant.is_none()
            && source.split_whitespace().any(|token| {
                token.trim_matches(|c: char| {
                    matches!(c, ',' | ';' | ':' | '!' | '"' | '«' | '»' | '(' | ')')
                }) == brand
            }))
}

fn normalize(text: &str) -> String {
    let text = text.trim().trim_end_matches('/').to_lowercase();
    let text = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(&text);
    text.strip_prefix("www.")
        .unwrap_or(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn purchase_links(
    receipts: &[Receipt],
    pickups: &PaymentIndex,
    purchases: &PaymentIndex,
    operations: &[Operation],
    hints: &BTreeMap<OperationId, PaymentHint>,
) -> Vec<(usize, usize)> {
    let used: BTreeSet<_> = receipts
        .iter()
        .filter_map(|r| r.operation_id.as_ref())
        .collect();
    operations
        .iter()
        .enumerate()
        .filter_map(|(j, op)| {
            let (asset, amount) = op.purchase()?;
            if asset.as_str() != "RUB" || used.contains(&op.id) {
                return None;
            }
            let until = op.occurred_at.checked_add_signed(PAYMENT_HORIZON)?;
            let i = pickups.unique(amount, op.occurred_at, until)?;
            let time = receipts[i].occurred_at?;
            let from = time.checked_sub_signed(PAYMENT_HORIZON)?;
            let merchant = match hints.get(&op.id) {
                Some(PaymentHint::Merchant(name)) => Some(name.as_str()),
                _ => None,
            };
            (purchases.unique(amount, from, time) == Some(j)
                && merchant_matches(&receipts[i], merchant, op.description.as_deref()))
            .then_some((i, j))
        })
        .collect()
}

pub(super) fn attach(
    receipts: &mut [Receipt],
    operations: &[Operation],
    purchases: &PaymentIndex,
    hints: &BTreeMap<OperationId, PaymentHint>,
) {
    let (matches, pickups) = pairs(receipts);
    for (i, j) in matches {
        receipts[i].prepayment_id = Some(receipts[j].id.clone());
        if let Some(id) = &receipts[j].operation_id {
            receipts[i].operation_id = Some(id.clone());
        }
    }
    if !pickups.by_amount.is_empty() {
        for (i, j) in purchase_links(receipts, &pickups, purchases, operations, hints) {
            receipts[i].operation_id = Some(operations[j].id.clone());
        }
    }
}
