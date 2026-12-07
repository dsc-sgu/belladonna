use super::Application;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

pub use crate::domain::ledger::{AccountType, PostingDraft, PostingSide};

#[derive(Serialize, sqlx::FromRow)]
pub struct BookView {
    pub id: String,
    pub name: String,
    pub currency_code: String,
    pub recognition_policy: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountDraft {
    pub book_id: String,
    pub name: String,
    pub account_type: AccountType,
    pub starts_on: String,
    pub opening_minor: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct AccountView {
    pub id: String,
    pub book_id: String,
    pub name: String,
    pub account_type: AccountType,
    pub accounting_start_date: Option<String>,
    pub opening_transaction_id: Option<String>,
    pub archived_at: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct PostingView {
    pub id: String,
    pub account_id: String,
    pub side: PostingSide,
    pub amount_minor: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct JournalEntry {
    pub id: String,
    pub accounting_date: String,
    pub transaction_kind: String,
    pub manual_root_id: Option<String>,
    pub revision: i64,
    pub description: String,
    #[sqlx(skip)]
    pub postings: Vec<PostingView>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualTransactionDraft {
    pub book_id: String,
    pub accounting_date: String,
    pub description: String,
    pub postings: Vec<PostingDraft>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct BookExpenseLine {
    pub account_id: String,
    pub account_name: String,
    pub amount_minor: i64,
}

#[derive(Serialize)]
pub struct BookExpenseReport {
    pub currency_code: String,
    pub total_minor: i64,
    pub accounts: Vec<BookExpenseLine>,
}

#[derive(Serialize)]
pub struct SavingsRateComparison {
    pub currency_code: String,
    pub base: SavingsRatePeriod,
    pub comparison: SavingsRatePeriod,
    pub change_pp: Option<f64>,
    pub income_contribution_pp: Option<f64>,
    pub expense_accounts: Vec<SavingsRateExpense>,
}

#[derive(Serialize)]
pub struct SavingsRatePeriod {
    pub from: String,
    pub to: String,
    pub income_minor: i64,
    pub expense_minor: i64,
    /// A fraction (0.25 means 25%). Absent for nonpositive net income.
    pub savings_rate: Option<f64>,
}

#[derive(Serialize)]
pub struct SavingsRateExpense {
    pub account_id: String,
    pub account_name: String,
    pub base_minor: i64,
    pub comparison_minor: i64,
    pub contribution_pp: Option<f64>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct BookFlowLine {
    pub account_id: String,
    pub account_name: String,
    pub account_type: AccountType,
    pub base_minor: i64,
    pub comparison_minor: i64,
}

fn check_report_period([from, to]: [&str; 2]) -> Result<()> {
    for date in [from, to] {
        if date.len() != 10 {
            return Err(Error::Invalid("Укажите дату в формате ГГГГ-ММ-ДД"));
        }
        check_date(date)?;
    }
    if from > to {
        return Err(Error::Invalid(
            "Начало периода должно предшествовать его концу",
        ));
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)] // Only ratios are approximate; amounts and their differences are integers.
fn ratio(numerator: i128, denominator: i64) -> f64 {
    numerator as f64 / denominator as f64
}

fn savings_period(
    [from, to]: [&str; 2],
    income_minor: i64,
    expense_minor: i64,
) -> SavingsRatePeriod {
    SavingsRatePeriod {
        from: from.to_owned(),
        to: to.to_owned(),
        income_minor,
        expense_minor,
        savings_rate: (income_minor > 0).then(|| {
            ratio(
                i128::from(income_minor) - i128::from(expense_minor),
                income_minor,
            )
        }),
    }
}

fn flow_totals(lines: &[BookFlowLine], kind: AccountType) -> Result<(i64, i64)> {
    lines
        .iter()
        .filter(|line| line.account_type == kind)
        .try_fold((0_i64, 0_i64), |(base, comparison), line| {
            Some((
                base.checked_add(line.base_minor)?,
                comparison.checked_add(line.comparison_minor)?,
            ))
        })
        .ok_or(Error::Invalid("Переполнение суммы доходов или расходов"))
}

pub(super) fn check_date(date: &str) -> Result<()> {
    let format = time::macros::format_description!("[year]-[month]-[day]");
    time::Date::parse(date, format)
        .map(|_| ())
        .map_err(|_| Error::Invalid("Укажите дату в формате ГГГГ-ММ-ДД"))
}

impl Application {
    /// Opens a new ruble cash-basis book.
    ///
    /// # Errors
    /// Returns an error if its name is empty or storage fails.
    pub async fn create_book(&self, name: &str) -> Result<BookView> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("Укажите название книги"));
        }
        self.store.insert_book(name).await
    }

    /// Lists books in this data directory.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn get_books(&self) -> Result<Vec<BookView>> {
        self.store.books().await
    }

    /// Creates a ledger account and posts its nonzero opening balance.
    ///
    /// # Errors
    /// Returns an error for an invalid account, unknown book or failed write.
    pub async fn configure_account(&self, mut draft: AccountDraft) -> Result<AccountView> {
        draft.name = draft.name.trim().to_owned();
        if draft.name.is_empty() {
            return Err(Error::Invalid("Укажите название счёта"));
        }
        check_date(&draft.starts_on)?;
        self.store.configure_account(draft).await
    }

    /// Lists the selected book's accounts, optionally including archived accounts.
    ///
    /// # Errors
    /// Returns an error when the book is absent or storage cannot be read.
    pub async fn get_ledger_accounts(
        &self,
        book: &str,
        include_archived: bool,
    ) -> Result<Vec<AccountView>> {
        self.store.ledger_accounts(book, include_archived).await
    }

    /// Archives a zero-balance account without an active bank mapping.
    ///
    /// # Errors
    /// Returns an error if the account is in use, is protected or cannot be written.
    pub async fn archive_ledger_account(&self, book: &str, account: &str) -> Result<()> {
        self.store.archive_ledger_account(book, account).await
    }

    /// Closes an inclusive accounting period in the book.
    ///
    /// # Errors
    /// Returns an error for an invalid range, an overlapping period or failed write.
    pub async fn close_accounting_period(
        &self,
        book: &str,
        from: &str,
        to: &str,
    ) -> Result<String> {
        check_date(from)?;
        check_date(to)?;
        if from > to {
            return Err(Error::Invalid(
                "Начало периода должно предшествовать его концу",
            ));
        }
        self.store.close_accounting_period(book, from, to).await
    }

    /// Reopens the selected accounting period for new writings.
    ///
    /// # Errors
    /// Returns an error if the period is outside the book or storage fails.
    pub async fn reopen_accounting_period(&self, book: &str, period: &str) -> Result<()> {
        self.store.reopen_accounting_period(book, period).await
    }

    /// Reads the normal-side balance through the supplied date inclusively.
    ///
    /// # Errors
    /// Returns an error for an invalid date, unknown account or failed read.
    pub async fn account_balance(&self, account_id: &str, through: &str) -> Result<i64> {
        check_date(through)?;
        self.store.account_balance(account_id, through).await
    }

    /// Reads posted transactions and their postings in the selected book.
    ///
    /// # Errors
    /// Returns an error if the book is unknown or storage fails.
    pub async fn book_journal(&self, book_id: &str) -> Result<Vec<JournalEntry>> {
        self.store.book_journal(book_id).await
    }
    /// Posts a balanced manual transaction to one book.
    ///
    /// # Errors
    /// Returns an error for an invalid date, account or unbalanced transaction.
    pub async fn create_manual_transaction(&self, draft: ManualTransactionDraft) -> Result<String> {
        check_date(&draft.accounting_date)?;
        self.store.create_manual_transaction(draft).await
    }

    /// Returns recognized expenses by account over an inclusive date range.
    ///
    /// # Errors
    /// Returns an error for an invalid range, unknown book or failed read.
    pub async fn get_book_expense_report(
        &self,
        book: &str,
        from: &str,
        to: &str,
    ) -> Result<BookExpenseReport> {
        check_date(from)?;
        check_date(to)?;
        if from > to {
            return Err(Error::Invalid(
                "Начало периода должно предшествовать его концу",
            ));
        }
        self.store.book_expense_report(book, from, to).await
    }

    /// Compares the savings rate over two inclusive ranges of accounting dates.
    /// Opening balances and own-transfer principal do not affect either period.
    ///
    /// # Errors
    /// Returns an error for an invalid range, unknown book, overflow or failed read.
    pub async fn get_book_savings_rate(
        &self,
        book: &str,
        base: [&str; 2],
        comparison: [&str; 2],
    ) -> Result<SavingsRateComparison> {
        check_report_period(base)?;
        check_report_period(comparison)?;
        let (currency_code, flows) = self.store.book_flows(book, base, comparison).await?;
        let (i0, i1) = flow_totals(&flows, AccountType::Income)?;
        let (e0, e1) = flow_totals(&flows, AccountType::Expense)?;
        let base = savings_period(base, i0, e0);
        let comparison = savings_period(comparison, i1, e1);
        let comparable = i0 > 0 && i1 > 0;
        // 100 * E0 * (1/I0 - 1/I1), subtracting the incomes before conversion.
        let income_contribution_pp = comparable
            .then(|| ratio(100 * i128::from(e0), i0) * ratio(i128::from(i1) - i128::from(i0), i1));
        let change_pp = income_contribution_pp
            .map(|income_pp| income_pp + ratio(100 * (i128::from(e0) - i128::from(e1)), i1));
        let expense_accounts = flows
            .into_iter()
            .filter(|flow| flow.account_type == AccountType::Expense)
            .map(|flow| SavingsRateExpense {
                account_id: flow.account_id,
                account_name: flow.account_name,
                base_minor: flow.base_minor,
                comparison_minor: flow.comparison_minor,
                contribution_pp: comparable.then(|| {
                    ratio(
                        100 * (i128::from(flow.base_minor) - i128::from(flow.comparison_minor)),
                        i1,
                    )
                }),
            })
            .collect();
        Ok(SavingsRateComparison {
            currency_code,
            base,
            comparison,
            change_pp,
            income_contribution_pp,
            expense_accounts,
        })
    }
}
