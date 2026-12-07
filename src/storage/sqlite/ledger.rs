use super::{SqliteStore, new_id, timestamp};
use crate::application::{
    AccountDraft, AccountType, AccountView, BookExpenseLine, BookExpenseReport, BookFlowLine,
    BookView, JournalEntry, ManualTransactionDraft, PostingDraft, PostingSide, PostingView,
};
use crate::domain::ledger::validate_postings;
use crate::{Error, Result};
use sqlx::SqliteConnection;
use std::collections::BTreeMap;

const ACCOUNT: &str = "SELECT id, book_id, name, account_type, accounting_start_date,
    opening_transaction_id, archived_at FROM ledger_accounts WHERE id = ?";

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

    pub(crate) async fn books(&self) -> Result<Vec<BookView>> {
        Ok(sqlx::query_as(
            "SELECT id, name, currency_code, recognition_policy FROM books ORDER BY name, id",
        )
        .fetch_all(&self.pool)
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
        let opening = post_opening_balance(
            &mut tx,
            &draft.book_id,
            &id,
            &draft.starts_on,
            draft.account_type,
            draft.opening_minor.unwrap_or(0),
            "Начальный остаток",
        )
        .await?;
        sqlx::query("UPDATE ledger_accounts SET opening_transaction_id = ? WHERE id = ?")
            .bind(opening)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        let account = sqlx::query_as(ACCOUNT).bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(account)
    }

    pub(crate) async fn ledger_accounts(
        &self,
        book: &str,
        include_archived: bool,
    ) -> Result<Vec<AccountView>> {
        let mut tx = self.pool.begin().await?;
        check_book(&mut tx, book).await?;
        let accounts = sqlx::query_as(
            "SELECT id, book_id, name, account_type, accounting_start_date, opening_transaction_id, archived_at
             FROM ledger_accounts WHERE book_id = ? AND (? OR archived_at IS NULL) ORDER BY name, id",
        ).bind(book).bind(include_archived).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok(accounts)
    }

    pub(crate) async fn archive_ledger_account(&self, book: &str, account: &str) -> Result<()> {
        let updated = sqlx::query(
            "UPDATE ledger_accounts AS a SET archived_at = COALESCE(archived_at, ?)
             WHERE a.book_id = ? AND a.id = ? AND a.account_role IS NULL
               AND NOT EXISTS (SELECT 1 FROM bank_account_mappings m
                               WHERE m.book_id = a.book_id AND m.ledger_account_id = a.id)
               AND (SELECT COALESCE(SUM(CASE p.side WHEN 'debit' THEN p.amount_minor ELSE -p.amount_minor END), 0)
                    FROM postings p WHERE p.account_id = a.id) = 0",
        ).bind(timestamp()).bind(book).bind(account).execute(&self.pool).await?;
        if updated.rows_affected() != 1 {
            return Err(Error::Invalid(
                "Счёт отсутствует либо имеет остаток, сопоставление или системную роль",
            ));
        }
        Ok(())
    }

    pub(crate) async fn close_accounting_period(
        &self,
        book: &str,
        from: &str,
        to: &str,
    ) -> Result<String> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_book(&mut tx, book).await?;
        let overlap: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM accounting_periods WHERE book_id = ?
               AND starts_on <= ? AND ends_on >= ? AND (starts_on <> ? OR ends_on <> ?))",
        )
        .bind(book)
        .bind(to)
        .bind(from)
        .bind(from)
        .bind(to)
        .fetch_one(&mut *tx)
        .await?;
        if overlap {
            return Err(Error::Invalid(
                "Период пересекается с другим учётным периодом",
            ));
        }
        let id = sqlx::query_scalar(
            "INSERT INTO accounting_periods(id, book_id, starts_on, ends_on, status)
             VALUES (?, ?, ?, ?, 'closed') ON CONFLICT(book_id, starts_on)
             DO UPDATE SET status = 'closed' RETURNING id",
        )
        .bind(new_id())
        .bind(book)
        .bind(from)
        .bind(to)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub(crate) async fn reopen_accounting_period(&self, book: &str, period: &str) -> Result<()> {
        let result = sqlx::query(
            "UPDATE accounting_periods SET status = 'open' WHERE book_id = ? AND id = ?",
        )
        .bind(book)
        .bind(period)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() != 1 {
            return Err(Error::Invalid("Период не найден в этой книге"));
        }
        Ok(())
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
            "SELECT t.id, t.accounting_date, t.description, t.revision,
                    mt.original_id AS manual_root_id,
                    CASE WHEN r.transaction_id IS NOT NULL THEN 'refund'
                         WHEN mt.reversal_id IS NOT NULL THEN 'manual_reversal'
                         WHEN mp.transaction_id IS NOT NULL THEN 'manual_payment'
                         WHEN EXISTS(SELECT 1 FROM postings p JOIN settlement_recognition_parts sr
                                     ON sr.posting_id = p.id WHERE p.transaction_id = t.id) THEN 'settlement'
                         WHEN tr.outgoing_transaction_id IS NOT NULL OR tr.incoming_transaction_id IS NOT NULL THEN 'own_transfer'
                         WHEN a.revision = 1 THEN 'allocation'
                         WHEN a.revision > 1 THEN 'allocation_adjustment'
                         ELSE t.transaction_kind END AS transaction_kind
             FROM ledger_transactions t LEFT JOIN bank_allocations a ON a.transaction_id = t.id
             LEFT JOIN bank_refunds r ON r.transaction_id = t.id
             LEFT JOIN manual_payment_postings mp ON mp.transaction_id = t.id
             LEFT JOIN manual_transaction_changes mt ON t.id IN (mt.reversal_id, mt.transaction_id)
             LEFT JOIN own_transfers tr ON t.id IN (tr.outgoing_transaction_id, tr.incoming_transaction_id)
             WHERE t.book_id = ? ORDER BY t.accounting_date, t.id",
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
    pub(crate) async fn create_manual_transaction(
        &self,
        draft: ManualTransactionDraft,
    ) -> Result<String> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_book(&mut tx, &draft.book_id).await?;
        let id = post_transaction(
            &mut tx,
            &draft.book_id,
            &draft.accounting_date,
            "manual",
            draft.description.trim(),
            &draft.postings,
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub(crate) async fn book_expense_report(
        &self,
        book: &str,
        from: &str,
        to: &str,
    ) -> Result<BookExpenseReport> {
        let mut tx = self.pool.begin().await?;
        let currency_code = book_currency(&mut tx, book).await?;
        let accounts: Vec<BookExpenseLine> = sqlx::query_as(
            "SELECT a.id AS account_id, a.name AS account_name,
                    SUM(CASE p.side WHEN 'debit' THEN p.amount_minor ELSE -p.amount_minor END) AS amount_minor
             FROM ledger_transactions t JOIN postings p ON t.id = p.transaction_id
             JOIN ledger_accounts a ON p.account_id = a.id
             WHERE t.book_id = ? AND t.accounting_date BETWEEN ? AND ? AND a.account_type = 'expense'
             GROUP BY a.id ORDER BY a.name, a.id",
        ).bind(book).bind(from).bind(to).fetch_all(&mut *tx).await?;
        let total_minor = accounts.iter().try_fold(0_i64, |total, line| {
            total
                .checked_add(line.amount_minor)
                .ok_or(Error::Invalid("Переполнение суммы расходов"))
        })?;
        tx.commit().await?;
        Ok(BookExpenseReport {
            currency_code,
            total_minor,
            accounts,
        })
    }

    pub(crate) async fn book_flows(
        &self,
        book: &str,
        [base_from, base_to]: [&str; 2],
        [comparison_from, comparison_to]: [&str; 2],
    ) -> Result<(String, Vec<BookFlowLine>)> {
        let mut tx = self.pool.begin().await?;
        let currency_code = book_currency(&mut tx, book).await?;
        // Use the journal date of each entry, including each reversal. Own transfers
        // post principal to balance-sheet accounts; a separately posted fee is an expense.
        let lines = sqlx::query_as(
            "WITH flows AS (
                SELECT a.id AS account_id, a.name AS account_name, a.account_type, t.accounting_date,
                       CASE WHEN p.side = CASE a.account_type WHEN 'income' THEN 'credit' ELSE 'debit' END
                            THEN p.amount_minor ELSE -p.amount_minor END AS amount_minor
                FROM ledger_transactions t JOIN postings p ON t.id = p.transaction_id
                JOIN ledger_accounts a ON p.account_id = a.id
                WHERE t.book_id = ?1 AND t.transaction_kind <> 'opening_balance'
                  AND a.account_type IN ('income', 'expense')
                  AND (t.accounting_date BETWEEN ?2 AND ?3 OR t.accounting_date BETWEEN ?4 AND ?5)
             )
             SELECT account_id, account_name, account_type,
                    SUM(CASE WHEN accounting_date BETWEEN ?2 AND ?3 THEN amount_minor ELSE 0 END) AS base_minor,
                    SUM(CASE WHEN accounting_date BETWEEN ?4 AND ?5 THEN amount_minor ELSE 0 END) AS comparison_minor
             FROM flows GROUP BY account_id, account_name, account_type ORDER BY account_name, account_id",
        )
        .bind(book)
        .bind(base_from)
        .bind(base_to)
        .bind(comparison_from)
        .bind(comparison_to)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((currency_code, lines))
    }
}

async fn book_currency(db: &mut SqliteConnection, book: &str) -> Result<String> {
    sqlx::query_scalar("SELECT currency_code FROM books WHERE id = ?")
        .bind(book)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Invalid("Книга не найдена"))
}

pub(super) async fn check_book(db: &mut SqliteConnection, id: &str) -> Result<()> {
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

pub(super) async fn closed_period_ids(
    db: &mut SqliteConnection,
    book: &str,
    from: &str,
    to: &str,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM accounting_periods WHERE book_id = ? AND status = 'closed'
           AND starts_on <= ? AND ends_on >= ? ORDER BY starts_on",
    )
    .bind(book)
    .bind(to)
    .bind(from)
    .fetch_all(db)
    .await?)
}

pub(super) async fn post_opening_balance(
    db: &mut SqliteConnection,
    book: &str,
    account: &str,
    date: &str,
    account_type: AccountType,
    balance: i64,
    description: &str,
) -> Result<Option<String>> {
    if balance == 0 {
        return Ok(None);
    }
    let amount = balance
        .checked_abs()
        .ok_or(Error::Invalid("Переполнение начального остатка"))?;
    let opening = opening_account(db, book).await?;
    let side = if balance.is_positive() {
        account_type.normal_side()
    } else {
        account_type.normal_side().opposite()
    };
    let postings = [
        PostingDraft {
            account_id: account.to_owned(),
            side,
            amount_minor: amount,
        },
        PostingDraft {
            account_id: opening,
            side: side.opposite(),
            amount_minor: amount,
        },
    ];
    post_transaction(db, book, date, "opening_balance", description, &postings)
        .await
        .map(Some)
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
    let periods = closed_period_ids(db, book, date, date).await?;
    if !periods.is_empty() {
        return Err(Error::ClosedPeriods(periods));
    }
    check_posting_accounts(db, book, date, postings).await?;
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

pub(super) async fn check_posting_accounts(
    db: &mut SqliteConnection,
    book: &str,
    date: &str,
    postings: &[PostingDraft],
) -> Result<()> {
    for posting in postings {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ledger_accounts WHERE id = ? AND book_id = ?
             AND archived_at IS NULL AND (accounting_start_date IS NULL OR accounting_start_date <= ?))",
        ).bind(&posting.account_id).bind(book).bind(date).fetch_one(&mut *db).await?;
        if !valid {
            return Err(Error::Invalid("Счёт недоступен в книге на дату проведения"));
        }
    }
    Ok(())
}
