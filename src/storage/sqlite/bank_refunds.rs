use super::{
    SqliteStore,
    bank::{other_bank_entry_uses, posted_bank_entry, revise_bank_payment},
    command_outcomes::CommandOutcome,
    ledger::{check_posting_accounts, closed_period_ids, post_transaction},
};
use crate::application::{
    BankAllocationPart, BankRefundDraft, BankRefundPreview, PostingDraft, PostingSide,
};
use crate::{Error, Result};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn preview_bank_refund(
        &self,
        book: &str,
        credit: &str,
        draft: &BankRefundDraft,
    ) -> Result<BankRefundPreview> {
        let mut tx = self.pool.begin().await?;
        let (_, preview) = refund_plan(&mut tx, book, credit, draft).await?;
        tx.commit().await?;
        Ok(preview)
    }

    pub(crate) async fn confirm_bank_refund(
        &self,
        book: &str,
        credit: &str,
        draft: &BankRefundDraft,
    ) -> Result<String> {
        let command = CommandOutcome::new(
            &draft.command_id,
            "confirm_bank_refund",
            &(book, credit, draft),
        )?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let result = apply_refund(&mut tx, book, credit, draft).await?;
        command.save(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
}

async fn apply_refund(
    db: &mut SqliteConnection,
    book: &str,
    credit: &str,
    draft: &BankRefundDraft,
) -> Result<String> {
    let (currency, preview) = refund_plan(db, book, credit, draft).await?;
    if !preview.closed_period_ids.is_empty() {
        return Err(Error::ClosedPeriods(preview.closed_period_ids));
    }
    let id = post_transaction(
        db,
        book,
        &preview.accounting_date,
        "manual",
        "Возврат",
        &preview.postings,
    )
    .await?;
    sqlx::query(
        "INSERT INTO bank_refunds(book_id, bank_entry_id, original_bank_entry_id, transaction_id, currency_code,
                                  refund_document_id, original_purchase_id)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    ).bind(book).bind(credit).bind(&draft.original_bank_entry_id).bind(&id)
        .bind(&currency).bind(&draft.refund_document_id).bind(&draft.original_purchase_id).execute(&mut *db).await?;
    for part in &draft.parts {
        sqlx::query(
            "INSERT INTO bank_refund_parts(book_id, bank_entry_id, currency_code, account_id, amount_minor)
             VALUES (?, ?, ?, ?, ?)",
        ).bind(book).bind(credit).bind(&currency).bind(&part.account_id)
            .bind(part.amount_minor).execute(&mut *db).await?;
    }
    revise_bank_payment(db, credit).await?;
    Ok(id)
}

async fn refund_plan(
    db: &mut SqliteConnection,
    book: &str,
    credit: &str,
    draft: &BankRefundDraft,
) -> Result<(String, BankRefundPreview)> {
    let movement = posted_bank_entry(db, book, credit).await?;
    if movement.signed_amount_minor <= 0 {
        return Err(Error::Invalid("Для возврата нужно банковское зачисление"));
    }
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM bank_refunds WHERE book_id = ? AND bank_entry_id = ?)",
    )
    .bind(book)
    .bind(credit)
    .fetch_one(&mut *db)
    .await?;
    if exists {
        return Err(Error::Invalid(
            "Возврат по этому зачислению уже подтверждён",
        ));
    }
    if let Some(original) = &draft.original_bank_entry_id {
        let basis = posted_bank_entry(db, book, original).await?;
        if basis.signed_amount_minor >= 0 || basis.accounting_date > movement.accounting_date {
            return Err(Error::Invalid(
                "Возврат должен следовать за исходным списанием",
            ));
        }
    }
    let consumed = other_bank_entry_uses(db, book, credit, "refund").await?;
    let available = movement.signed_amount_minor - consumed;
    let mut remaining = available;
    let mut postings = Vec::with_capacity(draft.parts.len() + 1);
    for part in &draft.parts {
        check_refund_part(db, book, draft.original_bank_entry_id.as_deref(), part).await?;
        remaining = remaining
            .checked_sub(part.amount_minor)
            .filter(|value| *value >= 0)
            .ok_or(Error::Invalid("Сумма частей превышает сумму зачисления"))?;
        postings.push(PostingDraft {
            account_id: part.account_id.clone(),
            side: PostingSide::Credit,
            amount_minor: part.amount_minor,
        });
    }
    postings.push(PostingDraft {
        account_id: movement.clearing_account_id,
        side: PostingSide::Debit,
        amount_minor: available - remaining,
    });

    let date = movement.accounting_date;
    check_refund_evidence(
        db,
        draft,
        &movement.currency_code,
        &date,
        available - remaining,
    )
    .await?;
    check_posting_accounts(db, book, &date, &postings).await?;
    let periods = closed_period_ids(db, book, &date, &date).await?;
    Ok((
        movement.currency_code,
        BankRefundPreview {
            accounting_date: date,
            original_bank_entry_id: draft.original_bank_entry_id.clone(),
            refund_document_id: draft.refund_document_id.clone(),
            original_purchase_id: draft.original_purchase_id.clone(),
            available_minor: available,
            remaining_minor: remaining,
            postings,
            closed_period_ids: periods,
        },
    ))
}

async fn check_refund_evidence(
    db: &mut SqliteConnection,
    draft: &BankRefundDraft,
    currency: &str,
    date: &str,
    amount: i64,
) -> Result<()> {
    if let Some(document) = &draft.refund_document_id {
        let available: Option<i64> = sqlx::query_scalar(
            "SELECT COALESCE(r.electronic_amount_minor, r.reported_total_cents) - COALESCE((
                SELECT SUM(p.amount_minor) FROM bank_refunds f JOIN bank_refund_parts p
                  ON p.book_id = f.book_id AND p.bank_entry_id = f.bank_entry_id
                WHERE f.refund_document_id = r.id
             ), 0)
             FROM receipts r WHERE r.id = ? AND r.currency_code = ? AND r.fiscal_operation = 'sale_return'",
        ).bind(document).bind(currency).fetch_optional(&mut *db).await?;
        if available.is_none_or(|value| amount > value) {
            return Err(Error::Invalid(
                "Чек возврата отсутствует или не покрывает сумму в валюте платежа",
            ));
        }
    }
    if let Some(purchase) = &draft.original_purchase_id {
        let available: Option<i64> = sqlx::query_scalar(
            "SELECT a.amount_minor - COALESCE((
                SELECT SUM(p.amount_minor) FROM bank_refunds f JOIN bank_refund_parts p
                  ON p.book_id = f.book_id AND p.bank_entry_id = f.bank_entry_id
                LEFT JOIN purchase_aliases alias ON alias.alias_id = f.original_purchase_id
                WHERE COALESCE(alias.canonical_id, f.original_purchase_id) = a.id
             ), 0)
             FROM purchases a
             WHERE a.id = COALESCE((SELECT canonical_id FROM purchase_aliases WHERE alias_id = ?1), ?1)
               AND a.currency_code = ?2 AND a.acquired_on <= ?3",
        ).bind(purchase).bind(currency).bind(date).fetch_optional(db).await?;
        if available.is_none_or(|value| amount > value) {
            return Err(Error::Invalid(
                "Исходная покупка отсутствует или не покрывает сумму возврата",
            ));
        }
    }
    Ok(())
}

async fn check_refund_part(
    db: &mut SqliteConnection,
    book: &str,
    original: Option<&str>,
    part: &BankAllocationPart,
) -> Result<()> {
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ledger_accounts a
         WHERE a.id = ? AND a.book_id = ? AND a.account_role IS NULL
           AND a.account_type IN ('asset', 'expense')
           AND NOT EXISTS (SELECT 1 FROM bank_account_mappings m
                           WHERE m.book_id = a.book_id AND m.ledger_account_id = a.id))",
    )
    .bind(&part.account_id)
    .bind(book)
    .fetch_one(&mut *db)
    .await?;
    if !valid {
        return Err(Error::Invalid(
            "Счёт не подходит для возврата расхода или актива",
        ));
    }
    if let Some(original) = original {
        let available: i64 = sqlx::query_scalar(
            "SELECT COALESCE(a.amount_minor, 0) - COALESCE((
                SELECT SUM(p.amount_minor) FROM bank_refunds r JOIN bank_refund_parts p
                  ON p.book_id = r.book_id AND p.bank_entry_id = r.bank_entry_id
                WHERE r.book_id = ? AND r.original_bank_entry_id = ? AND p.account_id = ?
            ), 0)
            FROM (SELECT MAX(revision) AS revision FROM bank_allocations
                  WHERE book_id = ? AND bank_entry_id = ?) latest
            LEFT JOIN bank_allocation_parts a ON a.book_id = ? AND a.bank_entry_id = ?
                 AND a.account_id = ? AND a.revision = latest.revision",
        )
        .bind(book)
        .bind(original)
        .bind(&part.account_id)
        .bind(book)
        .bind(original)
        .bind(book)
        .bind(original)
        .bind(&part.account_id)
        .fetch_one(db)
        .await?;
        if part.amount_minor > available {
            return Err(Error::Invalid(
                "Сумма возврата превышает остаток по исходному счёту",
            ));
        }
    }
    Ok(())
}

pub(super) async fn check_refunded_basis(
    db: &mut SqliteConnection,
    book: &str,
    original: &str,
    parts: &[BankAllocationPart],
) -> Result<()> {
    let refunded: Vec<(String, i64)> = sqlx::query_as(
        "SELECT p.account_id, SUM(p.amount_minor)
         FROM bank_refunds r JOIN bank_refund_parts p
           ON p.book_id = r.book_id AND p.bank_entry_id = r.bank_entry_id
         WHERE r.book_id = ? AND r.original_bank_entry_id = ? GROUP BY p.account_id",
    )
    .bind(book)
    .bind(original)
    .fetch_all(db)
    .await?;
    if refunded.into_iter().any(|(account, amount)| {
        !parts
            .iter()
            .any(|part| part.account_id == account && part.amount_minor >= amount)
    }) {
        return Err(Error::Invalid(
            "Новая разбивка не покрывает уже подтверждённый возврат",
        ));
    }
    Ok(())
}
