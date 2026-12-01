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
    pub description: String,
    #[sqlx(skip)]
    pub postings: Vec<PostingView>,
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
}
