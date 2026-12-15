use super::{Error, Result};
use bank_statement::{BankOperation, OperationKind};
use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Rules {
    mcc: BTreeMap<String, String>,
    purchases: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub(super) struct Operation {
    bank_id: String,
    account_id: String,
    external_id: String,
    occurred_at: DateTime<FixedOffset>,
    offset_seconds: i32,
    amount_minor: i64,
    currency: String,
    kind: &'static str,
    description: Option<String>,
    category: Option<String>,
    bank_category: Option<String>,
    mcc: Option<String>,
    mcc_class: Option<String>,
    receipt: Option<Receipt>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Receipt {
    id: String,
    items: Vec<Item>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Item {
    title: Option<String>,
    amount_minor: i64,
    purchase_class: Option<String>,
}

impl Operation {
    pub(super) fn new(row: BankOperation, rules: &Rules) -> Result<Self> {
        let amount_minor = row.amount.minor;
        if matches!(amount_minor, 0 | i64::MIN) {
            return Err(Error::Invalid("Недопустимая сумма движения"));
        }
        let kind = match row.kind {
            Some(OperationKind::Card | OperationKind::OzonOrder) if amount_minor < 0 => "purchase",
            Some(OperationKind::CardRefund) => "refund",
            Some(OperationKind::Transfer | OperationKind::OwnTransfer) => "transfer",
            Some(OperationKind::Atm) => "cash",
            Some(OperationKind::Fee) => "fee",
            _ if amount_minor > 0 => "credit",
            _ => "other",
        };
        let mcc = row
            .mcc
            .filter(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()));
        Ok(Self {
            bank_id: row.bank_id,
            account_id: row.account_id,
            external_id: row.external_id,
            occurred_at: row.occurred_at,
            offset_seconds: row.occurred_at.offset().local_minus_utc(),
            amount_minor,
            currency: row.amount.currency,
            kind,
            description: row.description,
            category: row.user_category.or_else(|| row.bank_category.clone()),
            bank_category: row.bank_category,
            mcc_class: mcc.as_ref().and_then(|code| rules.mcc.get(code)).cloned(),
            mcc,
            receipt: None,
        })
    }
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
        for op in operations
            .iter_mut()
            .filter(|op| op.kind == "purchase" && op.currency == "RUB")
        {
            let minute = op
                .occurred_at
                .naive_local()
                .and_utc()
                .timestamp()
                .div_euclid(60);
            candidates
                .entry((minute, -op.amount_minor))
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
