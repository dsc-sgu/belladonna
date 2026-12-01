use super::{SqliteStore, new_id, timestamp};
use crate::application::{
    AccountDraft, AccountType, AccountView, BookView, JournalEntry, PostingDraft, PostingSide,
    PostingView,
};
use crate::domain::ledger::validate_postings;
use crate::{Error, Result};
use sqlx::SqliteConnection;
use std::collections::BTreeMap;

const ACCOUNT: &str = "SELECT id, book_id, name, account_type, accounting_start_date,
    opening_transaction_id FROM ledger_accounts WHERE id = ?";

impl SqliteStore {
    pub(crate) async fn insert_book(&self, name: &str) -> Result<BookView> {
        Ok(sqlx::query_as(
            "INSERT INTO books(id, name) VALUES (?, ?)
             RETURNING id, name, currency_code, recognition_policy",
        )
        .bind(new_id())
        .bind(name)
        .fetch_one(&self.pool)
        .await?)
    }

    pub(crate) async fn configure_account(&self, draft: AccountDraft) -> Result<AccountView> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_book(&mut tx, &draft.book_id).await?;
        let id = new_id();
        sqlx::query(
            "INSERT INTO ledger_accounts(id, book_id, name, account_type, accounting_start_date)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&draft.book_id)
        .bind(draft.name)
        .bind(draft.account_type)
        .bind(&draft.starts_on)
        .execute(&mut *tx)
        .await?;
        if let Some(balance) = draft.opening_minor.filter(|balance| *balance != 0) {
            let opening = opening_account(&mut tx, &draft.book_id).await?;
            let amount = balance
                .checked_abs()
                .ok_or(Error::Invalid("Переполнение начального остатка"))?;
            let side = if balance.is_positive() {
                draft.account_type.normal_side()
            } else {
                draft.account_type.normal_side().opposite()
            };
            let postings = [
                PostingDraft {
                    account_id: id.clone(),
                    side,
                    amount_minor: amount,
                },
                PostingDraft {
                    account_id: opening,
                    side: side.opposite(),
                    amount_minor: amount,
                },
            ];
            let transaction_id = post_transaction(
                &mut tx,
                &draft.book_id,
                &draft.starts_on,
                "opening_balance",
                "Начальный остаток",
                &postings,
            )
            .await?;
            sqlx::query("UPDATE ledger_accounts SET opening_transaction_id = ? WHERE id = ?")
                .bind(transaction_id)
                .bind(&id)
                .execute(&mut *tx)
                .await?;
        }
        let account = sqlx::query_as(ACCOUNT).bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(account)
    }

    pub(crate) async fn account_balance(&self, account_id: &str, through: &str) -> Result<i64> {
        let mut tx = self.pool.begin().await?;
        let kind: AccountType =
            sqlx::query_scalar("SELECT account_type FROM ledger_accounts WHERE id = ?")
                .bind(account_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Error::Invalid("Счёт не найден"))?;
        let balance = sqlx::query_scalar(
            "SELECT COALESCE(SUM(CASE WHEN p.side = ? THEN amount_minor ELSE -amount_minor END), 0)
             FROM postings p JOIN ledger_transactions t ON t.id = p.transaction_id
             WHERE p.account_id = ? AND t.accounting_date <= ?",
        )
        .bind(kind.normal_side())
        .bind(account_id)
        .bind(through)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(balance)
    }

    pub(crate) async fn book_journal(&self, book_id: &str) -> Result<Vec<JournalEntry>> {
        let mut tx = self.pool.begin().await?;
        check_book(&mut tx, book_id).await?;
        let mut entries: Vec<JournalEntry> = sqlx::query_as(
            "SELECT id, accounting_date, transaction_kind, description
             FROM ledger_transactions WHERE book_id = ? ORDER BY accounting_date, id",
        )
        .bind(book_id)
        .fetch_all(&mut *tx)
        .await?;
        let rows: Vec<(String, String, String, PostingSide, i64)> = sqlx::query_as(
            "SELECT transaction_id, id, account_id, side, amount_minor
             FROM postings WHERE book_id = ? ORDER BY transaction_id, line_no",
        )
        .bind(book_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut postings: BTreeMap<String, Vec<PostingView>> = BTreeMap::new();
        for (transaction, id, account_id, side, amount_minor) in rows {
            postings.entry(transaction).or_default().push(PostingView {
                id,
                account_id,
                side,
                amount_minor,
            });
        }
        for entry in &mut entries {
            entry.postings = postings.remove(&entry.id).unwrap_or_default();
        }
        tx.commit().await?;
        Ok(entries)
    }
}

async fn check_book(db: &mut SqliteConnection, id: &str) -> Result<()> {
    let found: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM books WHERE id = ?)")
        .bind(id)
        .fetch_one(db)
        .await?;
    if !found {
        return Err(Error::Invalid("Книга не найдена"));
    }
    Ok(())
}

async fn opening_account(db: &mut SqliteConnection, book_id: &str) -> Result<String> {
    sqlx::query(
        "INSERT INTO ledger_accounts(id, book_id, name, account_type, account_role)
         VALUES (?, ?, 'Начальный остаток', 'equity', 'opening_balance')
         ON CONFLICT(book_id, account_role) DO NOTHING",
    )
    .bind(new_id())
    .bind(book_id)
    .execute(&mut *db)
    .await?;
    Ok(sqlx::query_scalar(
        "SELECT id FROM ledger_accounts WHERE book_id = ? AND account_role = 'opening_balance'",
    )
    .bind(book_id)
    .fetch_one(db)
    .await?)
}

pub(super) async fn post_transaction(
    db: &mut SqliteConnection,
    book: &str,
    date: &str,
    kind: &str,
    description: &str,
    postings: &[PostingDraft],
) -> Result<String> {
    validate_postings(postings)?;
    let id = new_id();
    sqlx::query(
        "INSERT INTO ledger_transactions(id, book_id, accounting_date, transaction_kind, description, recorded_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    ).bind(&id).bind(book).bind(date).bind(kind).bind(description).bind(timestamp()).execute(&mut *db).await?;
    for (index, posting) in postings.iter().enumerate() {
        let position =
            i64::try_from(index).map_err(|_| Error::Invalid("Слишком много проводок"))?;
        sqlx::query(
            "INSERT INTO postings(id, book_id, transaction_id, account_id, line_no, side, amount_minor)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        ).bind(new_id()).bind(book).bind(&id).bind(&posting.account_id).bind(position)
            .bind(posting.side).bind(posting.amount_minor).execute(&mut *db).await?;
    }
    Ok(id)
}
