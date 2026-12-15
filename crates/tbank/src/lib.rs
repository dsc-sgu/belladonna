//! Операции из банковских выписок Т-Банка.

use chrono::NaiveDateTime;

pub mod csv;
pub mod ofx;
pub mod pdf;

#[derive(Debug, PartialEq, Eq)]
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

#[derive(Debug, PartialEq, Eq)]
pub enum OperationKind {
    Card,
    Transfer,
    OwnTransfer,
    Atm,
    Cashback,
}
