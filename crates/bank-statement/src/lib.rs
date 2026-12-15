//! Денежные операции после объединения выписок, без привязки к формату документа.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Money {
    /// Сумма в сотых долях единицы валюты со знаком из выписки.
    pub minor: i64,
    pub currency: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    Card,
    CardRefund,
    OzonOrder,
    Cashback,
    Atm,
    CreditRepay,
    Fee,
    Interest,
    OwnTransfer,
    AccountClose,
    Transfer,
    Other,
}

/// Денежное движение по счёту. Дополнительные сведения не меняют его идентичность,
/// время и сумму. Категория пользователя хранится отдельно от банковской.
#[derive(Debug, PartialEq, Eq)]
pub struct BankOperation {
    pub bank_id: String,
    pub account_id: String,
    pub external_id: String,
    pub occurred_at: DateTime<FixedOffset>,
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
    pub posted_on: Option<NaiveDate>,
    pub posted_time: Option<NaiveTime>,
    pub kind: Option<OperationKind>,
    pub card: Option<String>,
    pub mcc: Option<String>,
    pub message: Option<String>,
    pub rounding: Option<Money>,
    pub rounded_amount: Option<Money>,
    pub bonuses: Option<String>,
    pub analytics: Option<bool>,
    pub balance_after: Option<Money>,
    pub purchased_at: Option<NaiveDateTime>,
    pub accrual_period: Option<(NaiveDate, NaiveDate)>,
    pub merchant: Option<String>,
    pub counterparty: Option<String>,
    pub reference: Option<String>,
    pub channel: Option<String>,
}

impl BankOperation {
    /// Создаёт строку только из обязательных полей первичного источника.
    #[must_use]
    pub fn new(
        bank_id: String,
        account_id: String,
        external_id: String,
        occurred_at: DateTime<FixedOffset>,
        amount: Money,
    ) -> Self {
        Self {
            bank_id,
            account_id,
            external_id,
            occurred_at,
            amount,
            account_type: None,
            account_name: None,
            transaction_type: None,
            status: None,
            description: None,
            bank_category: None,
            user_category: None,
            original_amount: None,
            currency_symbol: None,
            exchange_rate: None,
            posted_on: None,
            posted_time: None,
            kind: None,
            card: None,
            mcc: None,
            message: None,
            rounding: None,
            rounded_amount: None,
            bonuses: None,
            analytics: None,
            balance_after: None,
            purchased_at: None,
            accrual_period: None,
            merchant: None,
            counterparty: None,
            reference: None,
            channel: None,
        }
    }
}
