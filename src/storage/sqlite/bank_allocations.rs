use super::{
    SqliteStore,
    ledger::{closed_period_ids, post_transaction},
    timestamp,
};
use crate::application::{
    BankAllocationDraft, BankAllocationOutcome, BankAllocationPart, BankAllocationVersion,
    PostingDraft, PostingSide,
};
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;
use std::collections::BTreeMap;

impl SqliteStore {
    pub(crate) async fn bank_allocation_history(
        &self,
        book: &str,
        entry: &str,
    ) -> Result<Vec<BankAllocationVersion>> {
        let mut tx = self.pool.begin().await?;
        let mut versions: Vec<BankAllocationVersion> = sqlx::query_as(
            "SELECT revision, transaction_id, confirmed_on, confirmed_at
             FROM bank_allocations WHERE book_id = ? AND bank_entry_id = ? ORDER BY revision",
        )
        .bind(book)
        .bind(entry)
        .fetch_all(&mut *tx)
        .await?;
        for version in &mut versions {
            version.parts = allocation_parts(&mut tx, book, entry, version.revision).await?;
        }
        tx.commit().await?;
        Ok(versions)
    }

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
         JOIN ledger_transactions t ON t.id = p.transaction_id AND t.transaction_kind = 'bank_movement'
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
    let periods =
        closed_period_ids(db, book, &payment.accounting_date, &payment.accounting_date).await?;
    if !periods.is_empty() {
        return Err(Error::ClosedPeriods(periods));
    }
    let previous = allocation_parts(db, book, entry, revision).await?;
    let (postings, remaining) =
        allocation_delta(db, book, &payment, previous, &draft.parts).await?;
    let transaction_id = if postings.is_empty() {
        None
    } else {
        let description = if revision == 0 {
            "Разнесение списания"
        } else {
            "Уточнение разнесения"
        };
        Some(
            post_transaction(
                db,
                book,
                &payment.accounting_date,
                "manual",
                description,
                &postings,
            )
            .await?,
        )
    };
    let revision = revision
        .checked_add(1)
        .ok_or(Error::Invalid("Переполнение версии разнесения"))?;
    sqlx::query(
        "INSERT INTO bank_allocations(book_id, bank_entry_id, revision, currency_code,
                                      transaction_id, confirmed_on, confirmed_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(book)
    .bind(entry)
    .bind(revision)
    .bind(&payment.currency_code)
    .bind(&transaction_id)
    .bind(&draft.confirmed_on)
    .bind(timestamp())
    .execute(&mut *db)
    .await?;
    for part in &draft.parts {
        sqlx::query(
            "INSERT INTO bank_allocation_parts(book_id, bank_entry_id, revision, currency_code, account_id, amount_minor)
             VALUES (?, ?, ?, ?, ?, ?)",
        ).bind(book).bind(entry).bind(revision).bind(&payment.currency_code).bind(&part.account_id)
            .bind(part.amount_minor).execute(&mut *db).await?;
    }
    Ok(BankAllocationOutcome {
        revision,
        transaction_id,
        accounting_date: payment.accounting_date,
        confirmed_on: draft.confirmed_on.clone(),
        unallocated_minor: remaining,
    })
}

async fn allocation_parts(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
    revision: i64,
) -> Result<Vec<BankAllocationPart>> {
    Ok(sqlx::query_as(
        "SELECT account_id, amount_minor FROM bank_allocation_parts
         WHERE book_id = ? AND bank_entry_id = ? AND revision = ? ORDER BY account_id",
    )
    .bind(book)
    .bind(entry)
    .bind(revision)
    .fetch_all(db)
    .await?)
}

async fn allocation_delta(
    db: &mut SqliteConnection,
    book: &str,
    payment: &PostedPayment,
    previous: Vec<BankAllocationPart>,
    parts: &[BankAllocationPart],
) -> Result<(Vec<PostingDraft>, i64)> {
    let previous_total: i64 = previous.iter().map(|part| part.amount_minor).sum();
    let mut changes: BTreeMap<String, i64> = previous
        .into_iter()
        .map(|part| (part.account_id, -part.amount_minor))
        .collect();
    let mut remaining = payment.available_minor;
    for part in parts {
        check_allocation_account(db, book, payment, &part.account_id).await?;
        remaining = remaining
            .checked_sub(part.amount_minor)
            .filter(|value| *value >= 0)
            .ok_or(Error::Invalid("Сумма частей превышает сумму списания"))?;
        *changes.entry(part.account_id.clone()).or_default() += part.amount_minor;
    }
    changes.insert(
        payment.clearing_account_id.clone(),
        previous_total - (payment.available_minor - remaining),
    );
    let postings = changes
        .into_iter()
        .filter(|(_, delta)| *delta != 0)
        .map(|(account_id, delta)| {
            let side = if delta.is_positive() {
                PostingSide::Debit
            } else {
                PostingSide::Credit
            };
            PostingDraft {
                account_id,
                side,
                amount_minor: delta.abs(),
            }
        })
        .collect();
    Ok((postings, remaining))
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
