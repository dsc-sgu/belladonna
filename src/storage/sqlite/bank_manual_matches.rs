use super::{
    SqliteStore,
    bank::{link_bank_entry, revise_bank_payment},
    ledger::post_transaction,
    timestamp,
};
use crate::application::{BankManualDecision, BankManualMatch, PostingDraft, PostingSide};
use crate::{Error, Result};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn pending_bank_manual_matches(
        &self,
        book: &str,
        entry: &str,
    ) -> Result<Vec<BankManualMatch>> {
        Ok(sqlx::query_as(
            "SELECT *, NULL AS decision FROM pending_bank_manual_matches
             WHERE book_id = ? AND bank_entry_id = ?
               AND manual_transaction_id NOT IN (SELECT transaction_id FROM changed_manual_transactions)
             ORDER BY manual_date, manual_transaction_id",
        )
        .bind(book)
        .bind(entry)
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn preview_bank_manual_match(
        &self,
        book: &str,
        entry: &str,
        transaction: &str,
    ) -> Result<BankManualMatch> {
        let mut db = self.pool.acquire().await?;
        Ok(bank_manual_candidate(&mut db, book, entry, transaction)
            .await?
            .comparison)
    }

    pub(crate) async fn confirm_bank_manual_match(
        &self,
        book: &str,
        entry: &str,
        transaction: &str,
        decision: BankManualDecision,
    ) -> Result<Option<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((saved, corrected)) = sqlx::query_as::<_, (BankManualDecision, Option<String>)>(
            "SELECT decision, corrected_transaction_id FROM bank_manual_match_decisions
             WHERE book_id = ? AND bank_entry_id = ? AND manual_transaction_id = ?",
        )
        .bind(book)
        .bind(entry)
        .bind(transaction)
        .fetch_optional(&mut *tx)
        .await?
        {
            if saved == decision {
                return Ok(corrected);
            }
            return Err(Error::Invalid("Для этой пары уже сохранено другое решение"));
        }
        let candidate = bank_manual_candidate(&mut tx, book, entry, transaction).await?;
        let (corrected, reversal) = match decision {
            BankManualDecision::Separate => (None, None),
            BankManualDecision::Correct => {
                let (corrected, reversal) =
                    correct_manual_payment(&mut tx, book, &candidate).await?;
                (Some(corrected), Some(reversal))
            }
        };
        sqlx::query(
            "INSERT INTO bank_manual_match_decisions(book_id, bank_entry_id, manual_transaction_id,
                currency_code, decision, corrected_transaction_id, reversal_transaction_id, confirmed_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        ).bind(book).bind(entry).bind(transaction).bind(&candidate.comparison.currency_code)
            .bind(decision).bind(&corrected).bind(reversal).bind(timestamp()).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(corrected)
    }
}

pub(super) async fn match_statement_payments(
    db: &mut SqliteConnection,
    statement: &str,
) -> Result<()> {
    match_registered_payments(db, statement).await?;
    sqlx::query(
        "WITH exact AS (
            SELECT c.*, COUNT(*) OVER (PARTITION BY c.book_id, c.bank_entry_id) AS manual_count,
                        COUNT(*) OVER (PARTITION BY c.posting_id) AS statement_count
            FROM pending_bank_manual_matches c
            WHERE c.manual_date = c.statement_date AND c.manual_signed_minor = c.statement_signed_minor
              AND c.manual_transaction_id NOT IN (SELECT transaction_id FROM changed_manual_transactions)
        )
        INSERT INTO bank_posting_links(book_id, bank_entry_id, posting_id, currency_code)
        SELECT c.book_id, c.bank_entry_id, c.posting_id, c.currency_code FROM exact c
        JOIN statement_entries s ON s.entry_id = c.bank_entry_id
        WHERE s.statement_id = ? AND c.manual_count = 1 AND c.statement_count = 1
          AND NOT EXISTS (SELECT 1 FROM manual_payment_postings m
                          WHERE m.transaction_id = c.manual_transaction_id)
          AND NOT EXISTS (SELECT 1 FROM registered_bank_payment_matches r
                          WHERE r.bank_entry_id = c.bank_entry_id)",
    ).bind(statement).execute(db).await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct RegisteredMatch {
    payment_id: String,
    bank_entry_id: String,
    book_id: String,
    currency_code: String,
    transaction_id: String,
}

async fn match_registered_payments(db: &mut SqliteConnection, statement: &str) -> Result<()> {
    let matches: Vec<RegisteredMatch> = sqlx::query_as(
        "WITH candidates AS (
            SELECT r.*, COUNT(*) OVER (PARTITION BY r.bank_entry_id) AS payments,
                        COUNT(*) OVER (PARTITION BY r.payment_id) AS entries
            FROM registered_bank_payment_matches r
         )
         SELECT c.payment_id, c.bank_entry_id, c.book_id, c.currency_code, c.transaction_id
         FROM candidates c JOIN statement_entries s ON s.entry_id = c.bank_entry_id
         WHERE s.statement_id = ? AND c.payments = 1 AND c.entries = 1
           AND NOT EXISTS (SELECT 1 FROM bank_payment_sources p WHERE p.bank_entry_id = c.bank_entry_id)
           AND NOT EXISTS (SELECT 1 FROM pending_bank_manual_matches m
                           WHERE m.bank_entry_id = c.bank_entry_id AND m.posting_id <> c.posting_id
                             AND m.manual_date = m.statement_date
                             AND m.manual_signed_minor = m.statement_signed_minor
                             AND m.manual_transaction_id NOT IN (SELECT transaction_id FROM changed_manual_transactions))",
    ).bind(statement).fetch_all(&mut *db).await?;
    for candidate in matches {
        sqlx::query(
            "INSERT INTO bank_payment_sources(bank_entry_id, payment_id, currency_code) VALUES (?, ?, ?)",
        ).bind(&candidate.bank_entry_id).bind(&candidate.payment_id).bind(&candidate.currency_code)
            .execute(&mut *db).await?;
        link_bank_entry(
            db,
            &candidate.book_id,
            &candidate.bank_entry_id,
            &candidate.currency_code,
            &candidate.transaction_id,
        )
        .await?;
        revise_bank_payment(db, &candidate.bank_entry_id).await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct ManualCandidate {
    #[sqlx(flatten)]
    comparison: BankManualMatch,
    posting_id: String,
    counterpart_account_id: String,
    side: PostingSide,
    description: String,
}

async fn bank_manual_candidate(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
    transaction: &str,
) -> Result<ManualCandidate> {
    sqlx::query_as(
        "SELECT c.*, d.decision FROM bank_manual_candidates c
         LEFT JOIN bank_manual_match_decisions d ON d.book_id = c.book_id
           AND d.bank_entry_id = c.bank_entry_id AND d.manual_transaction_id = c.manual_transaction_id
         WHERE c.book_id = ? AND c.bank_entry_id = ? AND c.manual_transaction_id = ?",
    ).bind(book).bind(entry).bind(transaction).fetch_optional(db).await?
        .ok_or(Error::Invalid("Ручная операция не соответствует счёту и направлению строки выписки"))
}

async fn correct_manual_payment(
    db: &mut SqliteConnection,
    book: &str,
    candidate: &ManualCandidate,
) -> Result<(String, String)> {
    let payment = &candidate.comparison;
    let occupied: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM bank_posting_links WHERE book_id = ?
                          AND (bank_entry_id = ? OR posting_id = ?))
             OR EXISTS(SELECT 1 FROM bank_manual_match_decisions WHERE book_id = ? AND decision = 'correct'
                       AND ? IN (manual_transaction_id, corrected_transaction_id, reversal_transaction_id))",
    ).bind(book).bind(&payment.bank_entry_id).bind(&candidate.posting_id)
        .bind(book).bind(&payment.manual_transaction_id).fetch_one(&mut *db).await?;
    if occupied {
        return Err(Error::Invalid(
            "Выписка или ручная оплата уже отражена другим движением",
        ));
    }
    let economic_payment: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM manual_payment_postings WHERE transaction_id = ?1)
                OR EXISTS(SELECT 1 FROM changed_manual_transactions WHERE transaction_id = ?1)",
    )
    .bind(&payment.manual_transaction_id)
    .fetch_one(&mut *db)
    .await?;
    if economic_payment {
        return Err(Error::Invalid(
            "Сначала согласуйте сумму зарегистрированного платежа и его назначений",
        ));
    }
    let old_amount = payment.manual_signed_minor.abs();
    let new_amount = payment
        .statement_signed_minor
        .checked_abs()
        .ok_or(Error::Invalid("Переполнение суммы выписки"))?;
    let make_postings = |side: PostingSide, amount_minor| {
        [
            PostingDraft {
                account_id: payment.money_account_id.clone(),
                side,
                amount_minor,
            },
            PostingDraft {
                account_id: candidate.counterpart_account_id.clone(),
                side: side.opposite(),
                amount_minor,
            },
        ]
    };
    let reversal = post_transaction(
        db,
        book,
        &payment.manual_date,
        "manual",
        "Сторно ручной оплаты по выписке",
        &make_postings(candidate.side.opposite(), old_amount),
    )
    .await?;
    let corrected = post_transaction(
        db,
        book,
        &payment.statement_date,
        "manual",
        &candidate.description,
        &make_postings(candidate.side, new_amount),
    )
    .await?;
    link_bank_entry(
        db,
        book,
        &payment.bank_entry_id,
        &payment.currency_code,
        &corrected,
    )
    .await?;
    Ok((corrected, reversal))
}
