use super::model::{MovementKind, Operation, OperationKind, component};
use super::{
    AccountId, AccountNumber, AssetId, BankId, Error, OperationId, Result, Ticker, decimal,
};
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
    pub id: AccountId,
    pub kind: AccountKind,
    pub name: Option<String>,
    pub bank_id: Option<BankId>,
    pub number: Option<AccountNumber>,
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
    pub id: AssetId,
    pub kind: AssetKind,
    pub name: Option<String>,
    pub ticker: Option<Ticker>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub asset_id: AssetId,
    pub currency: AssetId,
    pub quoted_at: DateTime<FixedOffset>,
    #[serde(deserialize_with = "decimal::deserialize")]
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
    accounts: BTreeMap<AccountId, Account>,
    assets: BTreeMap<AssetId, Asset>,
    operations: BTreeMap<OperationId, Operation>,
    prices: BTreeMap<(AssetId, AssetId, DateTime<FixedOffset>), Price>,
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
        let id = AccountId::from(format!(
            "bank:{}:{}",
            component(&row.bank_id),
            component(&row.account_id)
        ));
        self.accounts
            .entry(id.clone())
            .or_insert_with_key(|key| Account {
                id: key.clone(),
                kind: AccountKind::Bank,
                name: row.account_name.clone(),
                bank_id: Some(row.bank_id.clone().into()),
                number: Some(row.account_id.clone().into()),
            });
        let currency = self
            .assets
            .entry(row.amount.currency.clone().into())
            .or_insert_with_key(|key| Asset {
                id: key.clone(),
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
            if account.id.as_str().trim().is_empty() || account.id.as_str().starts_with("bank:") {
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
            if asset.id.as_str().trim().is_empty() {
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
            if op.id.as_str().trim().is_empty() || op.id.as_str().starts_with("bank:") {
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

    fn currency(&self, id: &AssetId) -> bool {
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
                if movement.quantity.is_zero() || !decimal::fits(movement.quantity) {
                    return Err(Error::Invalid("Недопустимое количество актива"));
                }
            }
            if op.kind == OperationKind::Purchase
                && !op.purchase().is_some_and(|(id, _)| self.currency(id))
            {
                return Err(Error::Invalid(
                    "Для покупки нужно одно основное списание в валюте",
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
                ) || trade.id.as_str().trim().is_empty()
                    || trade.execution_price <= Decimal::ZERO
                    || !decimal::fits(trade.execution_price)
                    || !self.currency(&trade.currency))
            {
                return Err(Error::Invalid("Некорректные данные сделки"));
            }
        }
        for quote in self.prices.values() {
            if !self.assets.contains_key(&quote.asset_id)
                || !self.currency(&quote.currency)
                || quote.price <= Decimal::ZERO
                || !decimal::fits(quote.price)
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
