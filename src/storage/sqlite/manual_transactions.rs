use super::{
    SqliteStore, command_outcomes::CommandOutcome, ledger::post_transaction,
    settlement::check_revision,
};
use crate::application::{
    ManualTransactionChange, ManualTransactionChangeDraft, ManualTransactionVersion, PostingDraft,
};
use crate::{Error, Result};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn manual_transaction_history(
        &self,
        book: &str,
        transaction: &str,
    ) -> Result<Vec<ManualTransactionVersion>> {
        let mut tx = self.pool.begin().await?;
        manual_root_currency(&mut tx, book, transaction).await?;
        let mut history = vec![original_version(transaction)];
        history.extend(sqlx::query_as::<_, ManualTransactionVersion>(
            "SELECT revision, transaction_id, reversal_id, reason FROM manual_transaction_changes
             WHERE book_id = ? AND original_id = ? ORDER BY revision",
        ).bind(book).bind(transaction).fetch_all(&mut *tx).await?);
        tx.commit().await?;
        Ok(history)
    }

    pub(crate) async fn change_manual_transaction(
        &self,
        book: &str,
        transaction: &str,
        draft: &ManualTransactionChangeDraft,
    ) -> Result<ManualTransactionVersion> {
        let command = CommandOutcome::new(
            &draft.command_id,
            "change_manual_transaction",
            &(book, transaction, draft),
        )?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let version = apply_change(&mut tx, book, transaction, draft).await?;
        command.save(&mut tx, &version).await?;
        tx.commit().await?;
        Ok(version)
    }
}

fn original_version(transaction: &str) -> ManualTransactionVersion {
    ManualTransactionVersion {
        revision: 1,
        transaction_id: Some(transaction.to_owned()),
        reversal_id: None,
        reason: None,
    }
}

async fn manual_root_currency(
    db: &mut SqliteConnection,
    book: &str,
    transaction: &str,
) -> Result<String> {
    sqlx::query_scalar(
        "SELECT t.currency_code FROM ledger_transactions t WHERE t.book_id = ? AND t.id = ?
          AND t.transaction_kind = 'manual'
          AND NOT EXISTS (SELECT 1 FROM bank_allocations a WHERE a.transaction_id = t.id)
          AND NOT EXISTS (SELECT 1 FROM bank_refunds r WHERE r.transaction_id = t.id)
          AND NOT EXISTS (SELECT 1 FROM own_transfers tr WHERE t.id IN (tr.outgoing_transaction_id, tr.incoming_transaction_id))
          AND NOT EXISTS (SELECT 1 FROM manual_payment_postings mp WHERE mp.transaction_id = t.id)
          AND NOT EXISTS (SELECT 1 FROM bank_manual_match_decisions m
                          WHERE m.decision = 'correct' AND t.id IN (m.manual_transaction_id,
                                      m.reversal_transaction_id, m.corrected_transaction_id))
          AND NOT EXISTS (SELECT 1 FROM manual_transaction_changes c WHERE t.id IN (c.transaction_id, c.reversal_id))",
    ).bind(book).bind(transaction).fetch_optional(db).await?
        .ok_or(Error::Invalid("Ручная транзакция не найдена в книге"))
}

async fn apply_change(
    db: &mut SqliteConnection,
    book: &str,
    transaction: &str,
    draft: &ManualTransactionChangeDraft,
) -> Result<ManualTransactionVersion> {
    let currency = manual_root_currency(db, book, transaction).await?;
    let latest: ManualTransactionVersion = sqlx::query_as(
        "SELECT revision, transaction_id, reversal_id, reason FROM manual_transaction_changes
         WHERE book_id = ? AND original_id = ? ORDER BY revision DESC LIMIT 1",
    )
    .bind(book)
    .bind(transaction)
    .fetch_optional(&mut *db)
    .await?
    .unwrap_or_else(|| original_version(transaction));
    check_revision(transaction, draft.expected_revision, latest.revision)?;
    let active = latest
        .transaction_id
        .as_deref()
        .ok_or(Error::Invalid("Транзакция уже аннулирована"))?;
    let linked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM postings p JOIN bank_posting_links l ON l.posting_id = p.id WHERE p.transaction_id = ?)",
    ).bind(active).fetch_one(&mut *db).await?;
    if linked {
        return Err(Error::Invalid("Ручная транзакция связана с выпиской"));
    }
    let old_date: String =
        sqlx::query_scalar("SELECT accounting_date FROM ledger_transactions WHERE id = ?")
            .bind(active)
            .fetch_one(&mut *db)
            .await?;
    let reversal_date = match &draft.change {
        ManualTransactionChange::Amend { .. } => old_date.as_str(),
        ManualTransactionChange::Cancel { accounting_date } => {
            if accounting_date < &old_date {
                return Err(Error::Invalid("Дата аннулирования предшествует транзакции"));
            }
            accounting_date
        }
    };
    let reversal = reverse_transaction(db, book, active, reversal_date).await?;
    let replacement = match &draft.change {
        ManualTransactionChange::Amend {
            accounting_date,
            description,
            postings,
        } => Some(
            post_transaction(
                db,
                book,
                accounting_date,
                "manual",
                description.trim(),
                postings,
            )
            .await?,
        ),
        ManualTransactionChange::Cancel { .. } => None,
    };
    let revision = latest
        .revision
        .checked_add(1)
        .ok_or(Error::Invalid("Переполнение версии транзакции"))?;
    Ok(sqlx::query_as(
        "INSERT INTO manual_transaction_changes(book_id, original_id, revision, currency_code, transaction_id, reversal_id, reason)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING revision, transaction_id, reversal_id, reason",
    ).bind(book).bind(transaction).bind(revision).bind(currency).bind(replacement)
        .bind(reversal).bind(draft.reason.trim()).fetch_one(db).await?)
}

async fn reverse_transaction(
    db: &mut SqliteConnection,
    book: &str,
    transaction: &str,
    date: &str,
) -> Result<String> {
    let mut postings: Vec<PostingDraft> = sqlx::query_as(
        "SELECT account_id, side, amount_minor FROM postings WHERE transaction_id = ? ORDER BY line_no",
    ).bind(transaction).fetch_all(&mut *db).await?;
    for posting in &mut postings {
        posting.side = posting.side.opposite();
    }
    post_transaction(
        db,
        book,
        date,
        "manual",
        "Сторно ручной транзакции",
        &postings,
    )
    .await
}
