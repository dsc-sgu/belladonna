use super::{
    AccountId, AssetId, Category, Error, ExternalId, Mcc, OperationId, PurchaseClass, ReceiptId,
    Result, TradeId, decimal,
};
use bank_statement::{BankOperation, OperationKind as BankKind};
use chrono::{DateTime, FixedOffset, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Rules {
    mcc: BTreeMap<Mcc, PurchaseClass>,
    purchases: BTreeMap<String, PurchaseClass>,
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

/// Изменение количества актива. Идентификатор счёта нельзя использовать вместо актива.
///
/// ```compile_fail,E0308
/// use belladonna::finance::{AccountId, AssetId};
/// let account = AccountId::from("broker");
/// let asset: AssetId = account;
/// ```
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Movement {
    pub account_id: AccountId,
    pub asset_id: AssetId,
    #[serde(deserialize_with = "decimal::deserialize")]
    pub quantity: Decimal,
    #[serde(default)]
    pub kind: MovementKind,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trade {
    pub id: TradeId,
    #[serde(deserialize_with = "decimal::deserialize")]
    pub execution_price: Decimal,
    pub currency: AssetId,
    pub settlement_date: Option<NaiveDate>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: OperationId,
    pub occurred_at: DateTime<FixedOffset>,
    pub kind: OperationKind,
    pub movements: Vec<Movement>,
    pub trade: Option<Trade>,
    pub description: Option<String>,
    pub category: Option<Category>,
    pub mcc: Option<Mcc>,
    pub bank_category: Option<Category>,
    pub external_id: Option<ExternalId>,
    #[serde(skip)]
    pub mcc_class: Option<PurchaseClass>,
    #[serde(skip)]
    pub receipt: Option<Receipt>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Receipt {
    pub id: ReceiptId,
    pub items: Vec<Item>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    pub title: Option<String>,
    pub amount: Decimal,
    pub purchase_class: Option<PurchaseClass>,
}

impl Operation {
    pub(super) fn bank(row: BankOperation, account_id: AccountId) -> Result<Self> {
        let amount = row.amount.minor;
        if amount == 0 {
            return Err(Error::Invalid("Недопустимая сумма движения"));
        }
        let kind = match row.kind {
            Some(BankKind::Card | BankKind::OzonOrder) if amount < 0 => OperationKind::Purchase,
            Some(BankKind::CardRefund) => OperationKind::Refund,
            // В CSV зарплата может быть помечена пользователем как доход при
            // банковской категории «Пополнения». Своим переводам это не меняет тип.
            Some(BankKind::Transfer)
                if amount > 0
                    && row.user_category.as_deref() == Some("Зарплата")
                    && row.analytics != Some(false) =>
            {
                OperationKind::Income
            }
            Some(BankKind::Transfer | BankKind::OwnTransfer) => OperationKind::Transfer,
            Some(BankKind::Atm) if amount < 0 => OperationKind::Withdrawal,
            Some(BankKind::Atm) => OperationKind::Deposit,
            Some(BankKind::Interest) => OperationKind::Interest,
            Some(BankKind::Fee) => OperationKind::Fee,
            _ if amount > 0 => OperationKind::Income,
            _ => OperationKind::Other,
        };
        Ok(Self {
            id: format!("{account_id}:{}", component(&row.external_id)).into(),
            occurred_at: row.occurred_at,
            kind,
            movements: vec![Movement {
                account_id,
                asset_id: row.amount.currency.into(),
                quantity: Decimal::new(amount, 2),
                kind: MovementKind::Principal,
            }],
            trade: None,
            description: row.description,
            category: row.user_category.map(Category::from),
            bank_category: row.bank_category.map(Category::from),
            external_id: Some(row.external_id.into()),
            mcc: row.mcc.map(Mcc::from),
            mcc_class: None,
            receipt: None,
        })
    }

    pub(super) fn classify(&mut self, rules: &Rules) {
        if self.category.is_none() {
            self.category.clone_from(&self.bank_category);
        }
        self.mcc = self.mcc.take().filter(Mcc::is_valid);
        self.mcc_class = self
            .mcc
            .as_ref()
            .and_then(|code| rules.mcc.get(code))
            .cloned();
    }

    // С чеком сверяем только основную сумму, без налога и комиссии.
    pub(super) fn purchase(&self) -> Option<(&AssetId, Decimal)> {
        if self.kind != OperationKind::Purchase {
            return None;
        }
        let mut legs = self
            .movements
            .iter()
            .filter(|m| m.kind == MovementKind::Principal);
        let leg = legs.next()?;
        (legs.next().is_none() && leg.quantity < Decimal::ZERO)
            .then_some((&leg.asset_id, -leg.quantity))
    }
}

pub(super) fn component(id: &str) -> String {
    id.replace('%', "%25").replace(':', "%3A")
}

// У ФНС нет смещения: сопоставляем локальную минуту банка с локальной минутой кассы.
// Ключ не содержит счёт: одинаковые покупки на разных картах тоже неоднозначны.
type MatchKey = (i64, Decimal);

#[derive(Default)]
pub(super) struct Receipts(BTreeMap<ReceiptId, (MatchKey, Receipt)>);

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
        let id = ReceiptId::from(source.identity.map_or_else(
            || format!("fns:{}", source.key),
            |f| format!("{}:{}:{}", f.drive, f.document, f.sign),
        ));
        let key = (
            source
                .occurred_at
                .assume_utc()
                .unix_timestamp()
                .div_euclid(60),
            Decimal::new(total, 2),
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
                    amount: Decimal::new(item.sum, 2),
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
            let Some((_, amount)) = op.purchase().filter(|(id, _)| id.as_str() == "RUB") else {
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
