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
}
