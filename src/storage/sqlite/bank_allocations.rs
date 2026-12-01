use super::{SqliteStore, ledger::post_transaction, timestamp};
use crate::application::{BankAllocationDraft, BankAllocationOutcome, PostingDraft, PostingSide};
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn confirm_bank_allocation(
        &self,
        book: &str,
        entry: &str,
        draft: &BankAllocationDraft,
    ) -> Result<BankAllocationOutcome> {
        let hash = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(book, entry, draft))?)
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((kind, saved_hash, json)) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT command_kind, request_hash, result_json FROM command_outcomes WHERE command_id = ?",
        ).bind(&draft.command_id).fetch_optional(&mut *tx).await? {
            if kind != "confirm_bank_allocation" || saved_hash != hash {
                return Err(Error::CommandIdConflict);
            }
            return Ok(serde_json::from_str(&json)?);
        }
        let outcome = apply_bank_allocation(&mut tx, book, entry, draft).await?;
        sqlx::query(
            "INSERT INTO command_outcomes(command_id, command_kind, request_hash, result_json, committed_at)
             VALUES (?, 'confirm_bank_allocation', ?, ?, ?)",
        ).bind(&draft.command_id).bind(hash).bind(serde_json::to_string(&outcome)?)
            .bind(timestamp()).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(outcome)
    }
}

#[derive(sqlx::FromRow)]
struct PostedPayment {
    accounting_date: String,
    currency_code: String,
    available_minor: i64,
    clearing_account_id: String,
    bank_account_id: String,
}

async fn apply_bank_allocation(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
    draft: &BankAllocationDraft,
) -> Result<BankAllocationOutcome> {
    let payment: PostedPayment = sqlx::query_as(
        "SELECT e.accounting_date, e.currency_code, -e.signed_amount_minor AS available_minor,
                a.id AS clearing_account_id, p.account_id AS bank_account_id
         FROM bank_posting_links l
         JOIN bank_entries e ON e.id = l.bank_entry_id
         JOIN postings p ON p.id = l.posting_id
         JOIN ledger_accounts a ON a.book_id = l.book_id AND a.account_role = 'unallocated'
         WHERE l.book_id = ? AND e.id = ? AND e.signed_amount_minor < 0",
    )
    .bind(book)
    .bind(entry)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Invalid(
        "Списание по выписке ещё не проведено в книге",
    ))?;
    let revision: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(revision), 0) FROM bank_allocations WHERE book_id = ? AND bank_entry_id = ?",
    ).bind(book).bind(entry).fetch_one(&mut *db).await?;
    if revision != draft.expected_revision {
        return Err(Error::RevisionConflict {
            entity_id: entry.to_owned(),
            expected_revision: draft.expected_revision,
            current_revision: revision,
        });
    }
    if revision != 0 {
        return Err(Error::Invalid("Списание уже разнесено"));
    }

    let mut remaining = payment.available_minor;
    let mut postings = Vec::with_capacity(draft.parts.len() + 1);
    for part in &draft.parts {
        check_allocation_account(db, book, &payment, &part.account_id).await?;
        remaining = remaining
            .checked_sub(part.amount_minor)
            .filter(|value| *value >= 0)
            .ok_or(Error::Invalid("Сумма частей превышает сумму списания"))?;
        postings.push(PostingDraft {
            account_id: part.account_id.clone(),
            side: PostingSide::Debit,
            amount_minor: part.amount_minor,
        });
    }
    postings.push(PostingDraft {
        account_id: payment.clearing_account_id,
        side: PostingSide::Credit,
        amount_minor: payment.available_minor - remaining,
    });
    let transaction_id = post_transaction(
        db,
        book,
        &payment.accounting_date,
        "manual",
        "Разнесение списания",
        &postings,
    )
    .await?;
    sqlx::query(
        "INSERT INTO bank_allocations(book_id, bank_entry_id, revision, currency_code,
                                      transaction_id, confirmed_on, confirmed_at)
         VALUES (?, ?, 1, ?, ?, ?, ?)",
    )
    .bind(book)
    .bind(entry)
    .bind(&payment.currency_code)
    .bind(&transaction_id)
    .bind(&draft.confirmed_on)
    .bind(timestamp())
    .execute(&mut *db)
    .await?;
    for part in &draft.parts {
        sqlx::query(
            "INSERT INTO bank_allocation_parts(book_id, bank_entry_id, revision, currency_code, account_id, amount_minor)
             VALUES (?, ?, 1, ?, ?, ?)",
        ).bind(book).bind(entry).bind(&payment.currency_code).bind(&part.account_id)
            .bind(part.amount_minor).execute(&mut *db).await?;
    }
    Ok(BankAllocationOutcome {
        revision: 1,
        transaction_id: Some(transaction_id),
        accounting_date: payment.accounting_date,
        confirmed_on: draft.confirmed_on.clone(),
        unallocated_minor: remaining,
    })
}

async fn check_allocation_account(
    db: &mut SqliteConnection,
    book: &str,
    payment: &PostedPayment,
    account_id: &str,
) -> Result<()> {
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ledger_accounts a
             WHERE a.id = ? AND a.book_id = ? AND a.currency_code = ? AND a.account_role IS NULL
               AND a.id <> ? AND a.archived_at IS NULL
               AND (a.accounting_start_date IS NULL OR a.accounting_start_date <= ?)
               AND a.account_type IN ('asset', 'liability', 'expense')
               AND NOT EXISTS (SELECT 1 FROM bank_account_mappings m
                               WHERE m.book_id = a.book_id AND m.ledger_account_id = a.id))",
    )
    .bind(account_id)
    .bind(book)
    .bind(&payment.currency_code)
    .bind(&payment.bank_account_id)
    .bind(&payment.accounting_date)
    .fetch_one(&mut *db)
    .await?;
    if !valid {
        return Err(Error::Invalid("Счёт не подходит для разнесения списания"));
    }
    Ok(())
}
