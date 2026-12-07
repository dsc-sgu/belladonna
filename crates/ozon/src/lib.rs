//! Выписки Ozon Банка. Все денежные поля выражены в копейках.

use chrono::{NaiveDate, NaiveDateTime};

pub mod pdf;

#[derive(Debug)]
pub struct Statement {
    pub account: Option<String>,
    pub contract: Option<String>,
    pub period: Option<(NaiveDate, NaiveDate)>,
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
    pub time: NaiveDateTime,
    pub amount: i64,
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
