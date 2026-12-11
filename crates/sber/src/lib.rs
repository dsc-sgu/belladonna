//! Выписки Сбера. Денежные суммы выражены в копейках.

use chrono::{NaiveDate, NaiveDateTime};

pub mod pdf;

#[derive(Debug)]
pub struct Statement {
    pub incoming: i64,
    pub outgoing: i64,
    pub operations: Vec<Operation>,
}

#[derive(Debug)]
pub struct Operation {
    pub time: NaiveDateTime,
    pub processed_on: NaiveDate,
    pub authorization_code: String,
    /// Зачисления положительны, списания отрицательны.
    pub amount: i64,
    pub balance: i64,
    pub category: String,
    pub description: String,
    pub kind: OperationKind,
    pub counterparty: Option<String>,
    pub merchant: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OperationKind {
    Card,
    Transfer,
    OwnTransfer,
    Atm,
    Fee,
}
