use super::model::{MovementKind, Operation, OperationKind, component, decimal};
use super::{Error, Result};
use bank_statement::BankOperation;
use chrono::{DateTime, FixedOffset};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Bank,
    Brokerage,
    Iis,
    Cash,
    Other,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub id: String,
    pub kind: AccountKind,
    pub name: Option<String>,
    pub bank_id: Option<String>,
    pub number: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Currency,
    Stock,
    Bond,
    Fund,
    Crypto,
    Other,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub id: String,
    pub kind: AssetKind,
    pub name: Option<String>,
    pub ticker: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub asset_id: String,
    pub currency: String,
    pub quoted_at: DateTime<FixedOffset>,
    #[serde(deserialize_with = "decimal")]
    pub price: Decimal,
}

/// Нормализованные данные портфеля. Цены и количества в JSON передаются строками.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Portfolio {
    pub accounts: Vec<Account>,
    pub assets: Vec<Asset>,
    pub operations: Vec<Operation>,
    pub prices: Vec<Price>,
}

#[derive(Default)]
pub(super) struct Catalog {
    accounts: BTreeMap<String, Account>,
    assets: BTreeMap<String, Asset>,
    operations: BTreeMap<String, Operation>,
    prices: BTreeMap<(String, String, DateTime<FixedOffset>), Price>,
}

fn insert<K: Ord, V: Eq>(
    map: &mut BTreeMap<K, V>,
    key: K,
    value: V,
    conflict: &'static str,
) -> Result<()> {
    if let Some(previous) = map.get(&key) {
        if previous != &value {
            return Err(Error::Invalid(conflict));
        }
    } else {
        map.insert(key, value);
    }
    Ok(())
}

impl Catalog {
    pub(super) fn bank(&mut self, row: BankOperation) -> Result<()> {
        let id = format!(
            "bank:{}:{}",
            component(&row.bank_id),
            component(&row.account_id)
        );
        self.accounts.entry(id.clone()).or_insert_with(|| Account {
            id: id.clone(),
            kind: AccountKind::Bank,
            name: row.account_name.clone(),
            bank_id: Some(row.bank_id.clone()),
            number: Some(row.account_id.clone()),
        });
        let currency = self
            .assets
            .entry(row.amount.currency.clone())
            .or_insert_with(|| Asset {
                id: row.amount.currency.clone(),
                kind: AssetKind::Currency,
                name: None,
                ticker: None,
            });
        if currency.kind != AssetKind::Currency {
            return Err(Error::Invalid(
                "Код валюты выписки уже занят другим активом",
            ));
        }
        let op = Operation::bank(row, id)?;
        insert(
            &mut self.operations,
            op.id.clone(),
            op,
            "Конфликт банковских операций",
        )
    }

    pub(super) fn merge(&mut self, other: Portfolio) -> Result<()> {
        for account in other.accounts {
            if account.id.trim().is_empty() || account.id.starts_with("bank:") {
                return Err(Error::Invalid(
                    "Некорректный или зарезервированный ID счёта",
                ));
            }
            insert(
                &mut self.accounts,
                account.id.clone(),
                account,
                "Конфликт счетов",
            )?;
        }
        for asset in other.assets {
            if asset.id.trim().is_empty() {
                return Err(Error::Invalid("Пустой ID актива"));
            }
            insert(
                &mut self.assets,
                asset.id.clone(),
                asset,
                "Конфликт активов",
            )?;
        }
        for op in other.operations {
            if op.id.trim().is_empty() || op.id.starts_with("bank:") {
                return Err(Error::Invalid(
                    "Некорректный или зарезервированный ID операции",
                ));
            }
            insert(
                &mut self.operations,
                op.id.clone(),
                op,
                "Конфликт операций портфеля",
            )?;
        }
        for price in other.prices {
            let key = (
                price.asset_id.clone(),
                price.currency.clone(),
                price.quoted_at,
            );
            insert(&mut self.prices, key, price, "Конфликт котировок")?;
        }
        Ok(())
    }

    fn currency(&self, id: &str) -> bool {
        self.assets
            .get(id)
            .is_some_and(|a| a.kind == AssetKind::Currency)
    }

    pub(super) fn finish(self) -> Result<Portfolio> {
        if self.operations.is_empty() {
            return Err(Error::Invalid(
                "Нет движений: добавьте выписки банка или операции портфеля в raw",
            ));
        }
        for op in self.operations.values() {
            if op.movements.is_empty() {
                return Err(Error::Invalid("Операция без движений"));
            }
            for movement in &op.movements {
                if !self.accounts.contains_key(&movement.account_id)
                    || !self.assets.contains_key(&movement.asset_id)
                {
                    return Err(Error::Invalid(
                        "В движении указан неизвестный счёт или актив",
                    ));
                }
                if movement.quantity.is_zero() || !fits(movement.quantity) {
                    return Err(Error::Invalid("Недопустимое количество актива"));
                }
            }
            if op.kind == OperationKind::Purchase
                && !op.purchase().is_some_and(|(id, _)| self.currency(id))
            {
                return Err(Error::Invalid(
                    "Для покупки нужно одно основное списание с точностью до сотых долей валюты",
                ));
            }
            if matches!(
                op.kind,
                OperationKind::Buy | OperationKind::Sell | OperationKind::Exchange
            ) {
                let principal = || {
                    op.movements
                        .iter()
                        .filter(|m| m.kind == MovementKind::Principal)
                };
                if !principal().any(|debit| {
                    debit.quantity < Decimal::ZERO
                        && principal().any(|credit| {
                            credit.quantity > Decimal::ZERO && credit.asset_id != debit.asset_id
                        })
                }) {
                    return Err(Error::Invalid(
                        "Сделка требует списания и зачисления разных активов",
                    ));
                }
            }
            if let Some(trade) = &op.trade
                && (!matches!(
                    op.kind,
                    OperationKind::Buy | OperationKind::Sell | OperationKind::Exchange
                ) || trade.id.trim().is_empty()
                    || trade.execution_price <= Decimal::ZERO
                    || !fits(trade.execution_price)
                    || !self.currency(&trade.currency))
            {
                return Err(Error::Invalid("Некорректные данные сделки"));
            }
        }
        for quote in self.prices.values() {
            if !self.assets.contains_key(&quote.asset_id)
                || !self.currency(&quote.currency)
                || quote.price <= Decimal::ZERO
                || !fits(quote.price)
                || quote.asset_id == quote.currency
            {
                return Err(Error::Invalid(
                    "Некорректный актив, валюта или цена котировки",
                ));
            }
        }
        Ok(Portfolio {
            accounts: self.accounts.into_values().collect(),
            assets: self.assets.into_values().collect(),
            operations: self.operations.into_values().collect(),
            prices: self.prices.into_values().collect(),
        })
    }
}

// DECIMAL(38,18): не допускаем ни переполнения, ни округления при записи.
fn fits(value: Decimal) -> bool {
    value.scale() <= 18 && value.abs() < Decimal::from(10_u128.pow(20))
}
