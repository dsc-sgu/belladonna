//! Выписки Ozon Банка. Все денежные поля выражены в копейках.

use chrono::{FixedOffset, NaiveDate, NaiveDateTime};

pub mod pdf;

#[derive(Debug)]
pub struct Statement {
    pub document_number: Option<String>,
    pub generated_at: Option<NaiveDateTime>,
    pub currency_label: Option<String>,
    pub account_opened_on: Option<NaiveDate>,
    pub contract_date: Option<NaiveDate>,
    pub account: Option<String>,
    pub contract: Option<String>,
    pub period: Option<(NaiveDate, NaiveDate)>,
    /// Смещение времени операции, только если пояс указан в заголовке таблицы.
    pub operation_offset: Option<FixedOffset>,
    pub opening_balance: Option<i64>,
    pub closing_balance: Option<i64>,
    pub incoming: i64,
    pub outgoing: i64,
}

#[derive(Debug)]
pub struct ParseReport<T> {
    pub statement: Statement,
    pub parsed: Vec<T>,
    pub unparsed: Vec<RowError>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RowError {
    /// Первая строка в извлечённом PDF-тексте, начиная с единицы.
    pub line: usize,
    pub raw: String,
    pub reason: String,
}

impl ParseReport<Operation> {
    /// Зачисления и списания по разобранным операциям, в копейках, без знака.
    #[must_use]
    pub fn parsed_totals(&self) -> (i128, i128) {
        self.parsed.iter().fold((0, 0), |(incoming, outgoing), op| {
            let amount = i128::from(op.amount);
            (incoming + amount.max(0), outgoing - amount.min(0))
        })
    }

    /// Независимая проверка напечатанных остатков и оборотов (не критерий полноты разбора).
    #[must_use]
    pub fn balances_match(&self) -> Option<bool> {
        let s = &self.statement;
        Some(
            i128::from(s.opening_balance?) + i128::from(s.incoming) - i128::from(s.outgoing)
                == i128::from(s.closing_balance?),
        )
    }

    /// Сверяет остатки расширенной формы в порядке проводок (новые сверху).
    /// Без напечатанных остатков или операций сверка недоступна.
    #[must_use]
    pub fn running_balances_match(&self) -> Option<bool> {
        let mut balance = i128::from(self.statement.opening_balance?);
        self.parsed.first()?.balance_after?;
        for op in self.parsed.iter().rev() {
            balance += i128::from(op.amount);
            if balance != i128::from(op.balance_after?) {
                return Some(false);
            }
        }
        Some(balance == i128::from(self.statement.closing_balance?))
    }

    /// Все записи разобраны и оба итога совпадают с напечатанными.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.unparsed.is_empty()
            && self.parsed_totals()
                == (
                    i128::from(self.statement.incoming),
                    i128::from(self.statement.outgoing),
                )
    }
}

#[derive(Debug)]
pub struct Operation {
    pub document: String,
    /// Местное время в выписке, см. [`Statement::operation_offset`].
    pub time: NaiveDateTime,
    /// Дата и время обработки из второй строки расширенной формы.
    pub processed_at: Option<NaiveDateTime>,
    /// Остаток после операции в копейках.
    pub balance_after: Option<i64>,
    pub amount: i64,
    /// Сумма из второй колонки, если она напечатана (не подставляется из первой).
    pub original_amount: Option<(i64, String)>,
    pub purchased_at: Option<NaiveDateTime>,
    pub accrual_period: Option<(NaiveDate, NaiveDate)>,
    pub description: String,
    /// Строка операции до разбора полей, включая продолжения со следующих строк.
    pub raw: String,
    pub kind: OperationKind,
    pub counterparty: Option<String>,
    /// Название торговой точки в выписке, без исправлений и объединения магазинов.
    pub merchant: Option<String>,
    pub card: Option<String>,
    pub reference: Option<String>,
    pub channel: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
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

/// Сведения о закрытии счёта, не банковская проводка.
#[derive(Debug)]
pub struct ClosedAccount {
    pub account: String,
    pub product: String,
    pub opened_on: NaiveDate,
    pub closed_on: NaiveDate,
    pub interest_paid_minor: i64,
    pub currency_label: String,
    pub reason: String,
}
