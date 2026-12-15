use super::{Error, Result};
use bank_statement::{BankOperation, OperationKind as BankKind};
use chrono::{DateTime, FixedOffset, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Rules {
    mcc: BTreeMap<String, String>,
    purchases: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Purchase,
    Refund,
    Income,
    Transfer,
    Withdrawal,
    Deposit,
    Exchange,
    Buy,
    Sell,
    Dividend,
    Coupon,
    Interest,
    Fee,
    Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementKind {
    #[default]
    Principal,
    Commission,
    Tax,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Movement {
    pub account_id: String,
    pub asset_id: String,
    #[serde(deserialize_with = "decimal")]
    pub quantity: Decimal,
    #[serde(default)]
    pub kind: MovementKind,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trade {
    pub id: String,
    #[serde(deserialize_with = "decimal")]
    pub execution_price: Decimal,
    pub currency: String,
    pub settlement_date: Option<NaiveDate>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: String,
    pub occurred_at: DateTime<FixedOffset>,
    pub kind: OperationKind,
    pub movements: Vec<Movement>,
    pub trade: Option<Trade>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub mcc: Option<String>,
    pub bank_category: Option<String>,
    pub external_id: Option<String>,
    #[serde(skip)]
    pub mcc_class: Option<String>,
    #[serde(skip)]
    pub receipt: Option<Receipt>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Receipt {
    pub id: String,
    pub items: Vec<Item>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    pub title: Option<String>,
    pub amount_minor: i64,
    pub purchase_class: Option<String>,
}

// Не принимаем числа JSON: промежуточная обработка могла округлить их до f64.
pub(super) fn decimal<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Decimal, D::Error> {
    let text = String::deserialize(input)?;
    Decimal::from_str_exact(&text).map_err(serde::de::Error::custom)
}

impl Operation {
    pub(super) fn bank(row: BankOperation, account_id: String) -> Result<Self> {
        let amount = row.amount.minor;
        if matches!(amount, 0 | i64::MIN) {
            return Err(Error::Invalid("Недопустимая сумма движения"));
        }
        let kind = match row.kind {
            Some(BankKind::Card | BankKind::OzonOrder) if amount < 0 => OperationKind::Purchase,
            Some(BankKind::CardRefund) => OperationKind::Refund,
            Some(BankKind::Transfer | BankKind::OwnTransfer) => OperationKind::Transfer,
            Some(BankKind::Atm) if amount < 0 => OperationKind::Withdrawal,
            Some(BankKind::Atm) => OperationKind::Deposit,
            Some(BankKind::Interest) => OperationKind::Interest,
            Some(BankKind::Fee) => OperationKind::Fee,
            _ if amount > 0 => OperationKind::Income,
            _ => OperationKind::Other,
        };
        Ok(Self {
            id: format!("{account_id}:{}", component(&row.external_id)),
            occurred_at: row.occurred_at,
            kind,
            movements: vec![Movement {
                account_id,
                asset_id: row.amount.currency,
                quantity: Decimal::new(amount, 2),
                kind: MovementKind::Principal,
            }],
            trade: None,
            description: row.description,
            category: row.user_category.or_else(|| row.bank_category.clone()),
            bank_category: row.bank_category,
            external_id: Some(row.external_id),
            mcc: row.mcc,
            mcc_class: None,
            receipt: None,
        })
    }

    pub(super) fn classify(&mut self, rules: &Rules) {
        self.mcc = self
            .mcc
            .take()
            .filter(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()));
        self.mcc_class = self
            .mcc
            .as_ref()
            .and_then(|code| rules.mcc.get(code))
            .cloned();
    }

    // С чеком сверяем только основную сумму, без налога и комиссии.
    pub(super) fn purchase(&self) -> Option<(&str, i64)> {
        if self.kind != OperationKind::Purchase {
            return None;
        }
        let mut legs = self
            .movements
            .iter()
            .filter(|m| m.kind == MovementKind::Principal);
        let leg = legs.next()?;
        if legs.next().is_some()
            || leg.quantity >= Decimal::ZERO
            || leg.quantity.normalize().scale() > 2
        {
            return None;
        }
        let minor = (-leg.quantity).checked_mul(Decimal::ONE_HUNDRED)?;
        Some((&leg.asset_id, i64::try_from(minor).ok()?))
    }
}

pub(super) fn component(id: &str) -> String {
    id.replace('%', "%25").replace(':', "%3A")
}

// У ФНС нет смещения: сопоставляем локальную минуту банка с локальной минутой кассы.
// Ключ не содержит счёт: одинаковые покупки на разных картах тоже неоднозначны.
type MatchKey = (i64, i64);

#[derive(Default)]
pub(super) struct Receipts(BTreeMap<String, (MatchKey, Receipt)>);

impl Receipts {
    pub(super) fn add(&mut self, source: fns::Receipt<'_>, rules: &Rules) -> Result<()> {
        let total = source.reported_total;
        if source.operation_type != Some(1)
            || total <= 0
            || source.electronic_amount.is_some_and(|v| v != total)
        {
            return Ok(());
        }
        let Some(items) = source.items else {
            return Ok(());
        };
        let id = source.identity.map_or_else(
            || format!("fns:{}", source.key),
            |f| format!("{}:{}:{}", f.drive, f.document, f.sign),
        );
        let key = (
            source
                .occurred_at
                .assume_utc()
                .unix_timestamp()
                .div_euclid(60),
            total,
        );
        let receipt = Receipt {
            id: id.clone(),
            items: items
                .into_iter()
                .map(|item| Item {
                    purchase_class: item
                        .name
                        .as_ref()
                        .and_then(|title| rules.purchases.get(title.trim()))
                        .cloned(),
                    title: item.name,
                    amount_minor: item.sum,
                })
                .collect(),
        };
        if let Some((old_key, old)) = self.0.get(&id) {
            if *old_key != key || *old != receipt {
                return Err(Error::Invalid("Противоречивые данные одного чека ФНС"));
            }
        } else {
            self.0.insert(id, (key, receipt));
        }
        Ok(())
    }

    pub(super) fn attach(self, operations: &mut [Operation]) {
        let mut unique = BTreeMap::new();
        for (key, receipt) in self.0.into_values() {
            unique
                .entry(key)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(receipt));
        }
        let mut candidates = BTreeMap::new();
        for op in operations {
            let Some(("RUB", amount)) = op.purchase() else {
                continue;
            };
            let minute = op
                .occurred_at
                .naive_local()
                .and_utc()
                .timestamp()
                .div_euclid(60);
            candidates
                .entry((minute, amount))
                .and_modify(|entry| *entry = None)
                .or_insert(Some(op));
        }
        for (key, candidate) in candidates {
            if let Some(op) = candidate {
                op.receipt = unique.remove(&key).flatten();
            }
        }
    }
}
