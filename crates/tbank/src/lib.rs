//! Операции из банковских выписок Т-Банка.

use chrono::NaiveDateTime;

mod builder;
pub mod csv;
pub mod ofx;
pub mod pdf;

pub use builder::{BuildError, Builder};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Money {
    /// Сумма в сотых долях единицы валюты со знаком из выписки.
    pub minor: i64,
    pub currency: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Operation {
    pub account: String,
    /// Статус операции по данным банка, в том числе отказ.
    pub status: String,
    pub time: NaiveDateTime,
    pub time_precision: csv::TimePrecision,
    pub amount: Money,
    pub original_amount: Option<Money>,
    pub description: String,
    pub kind: OperationKind,
    pub bank_category: Option<String>,
    pub user_category: Option<String>,
    pub mcc: Option<String>,
    pub card: Option<String>,
    pub message: Option<String>,
    pub rounding: Option<Money>,
    pub rounded_amount: Option<Money>,
    /// Значение банка без предположения о валюте или виде бонусных единиц.
    pub bonuses: Option<String>,
    pub analytics: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    Card,
    Transfer,
    OwnTransfer,
    Atm,
    Cashback,
}

/// Денежное движение по счёту. Дополнительные сведения не меняют его идентичность,
/// время и сумму. Категория пользователя хранится отдельно от банковской.
#[derive(Debug, PartialEq, Eq)]
pub struct BankOperation {
    pub bank_id: String,
    pub account_id: String,
    pub external_id: String,
    pub occurred_at: chrono::DateTime<chrono::FixedOffset>,
    pub amount: Money,
    pub account_type: Option<String>,
    pub account_name: Option<String>,
    pub transaction_type: Option<String>,
    pub status: Option<String>,
    pub description: Option<String>,
    pub bank_category: Option<String>,
    pub user_category: Option<String>,
    pub original_amount: Option<Money>,
    pub currency_symbol: Option<String>,
    pub exchange_rate: Option<String>,
    pub posted_on: Option<chrono::NaiveDate>,
    pub posted_time: Option<chrono::NaiveTime>,
    pub kind: Option<OperationKind>,
    pub card: Option<String>,
    pub mcc: Option<String>,
    pub message: Option<String>,
    pub rounding: Option<Money>,
    pub rounded_amount: Option<Money>,
    pub bonuses: Option<String>,
    pub analytics: Option<bool>,
}
