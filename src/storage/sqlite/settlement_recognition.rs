use super::{
    SqliteStore,
    command_outcomes::CommandOutcome,
    ledger::{check_posting_accounts, closed_period_ids, post_transaction},
    settlement::{apply_repayment, read_payment, repayment_preview},
};
use crate::application::{
    PaymentDirection, PostingDraft, PostingSide, SettlementBookOutcome, SettlementBookPreview,
    SettlementDraft, SettlementRecognitionDraft,
};
use crate::{Error, Result};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn preview_settlement_with_recognition(
        &self,
        payment: &str,
        draft: &SettlementDraft,
        recognition: &SettlementRecognitionDraft,
    ) -> Result<SettlementBookPreview> {
        let mut tx = self.pool.begin().await?;
        let preview = recognition_plan(&mut tx, payment, draft, recognition).await?;
        tx.commit().await?;
        Ok(preview)
    }

    pub(crate) async fn confirm_settlement_with_recognition(
        &self,
        payment: &str,
        draft: &SettlementDraft,
        recognition: &SettlementRecognitionDraft,
    ) -> Result<SettlementBookOutcome> {
        let command = CommandOutcome::new(
            &draft.command_id,
            "settle_with_recognition",
            &(payment, draft, recognition),
        )?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let preview = recognition_plan(&mut tx, payment, draft, recognition).await?;
        if !preview.closed_period_ids.is_empty() {
            return Err(Error::ClosedPeriods(preview.closed_period_ids));
        }
        let settlement = apply_repayment(&mut tx, payment, draft).await?;
        let id = post_transaction(
            &mut tx,
            &recognition.book_id,
            &preview.accounting_date,
            "manual",
            "Признание погашения",
            &preview.postings,
        )
        .await?;
        record_recognition_parts(&mut tx, recognition, &id, &settlement.allocation_ids).await?;
        let result = SettlementBookOutcome {
            settlement,
            transaction_ids: vec![id],
            recognition_key: draft.command_id.clone(),
        };
        command.save(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
}

pub(super) async fn payment_clearing_accounts(
    db: &mut SqliteConnection,
    id: &str,
    book: &str,
) -> Result<(String, String)> {
    sqlx::query_as(
        "SELECT a.id, p.account_id FROM manual_payment_postings m
         JOIN ledger_accounts a ON a.book_id = m.book_id AND a.account_role = 'unallocated'
         JOIN postings p ON p.transaction_id = m.transaction_id AND p.line_no = 0
         WHERE m.payment_id = ?1 AND m.book_id = ?2
         UNION ALL
         SELECT a.id, p.account_id FROM bank_payment_sources s
         JOIN bank_posting_links l ON l.bank_entry_id = s.bank_entry_id
         JOIN postings p ON p.id = l.posting_id
         JOIN ledger_transactions t ON t.id = p.transaction_id AND t.transaction_kind = 'bank_movement'
         JOIN ledger_accounts a ON a.book_id = l.book_id AND a.account_role = 'unallocated'
         WHERE s.payment_id = ?1 AND l.book_id = ?2",
    )
    .bind(id)
    .bind(book)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Invalid(
        "Сначала проведите денежную сторону платежа в выбранной книге",
    ))
}

async fn recognition_plan(
    db: &mut SqliteConnection,
    id: &str,
    draft: &SettlementDraft,
    recognition: &SettlementRecognitionDraft,
) -> Result<SettlementBookPreview> {
    let settlement = repayment_preview(db, id, draft).await?;
    let payment = read_payment(&mut *db, id).await?;
    let book = &recognition.book_id;
    let (clearing, money) = payment_clearing_accounts(db, id, book).await?;
    let side = match payment.direction {
        PaymentDirection::Outgoing => PostingSide::Debit,
        PaymentDirection::Incoming => PostingSide::Credit,
    };
    let mut postings = Vec::with_capacity(recognition.classifications.len() + 1);
    for part in &recognition.classifications {
        let compatible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ledger_accounts a WHERE a.id = ?1 AND a.id <> ?2
              AND a.book_id = ?3 AND a.account_role IS NULL
              AND a.account_type IN (CASE ?4 WHEN 'debit' THEN 'liability' ELSE 'asset' END,
                                     CASE ?4 WHEN 'debit' THEN 'expense' ELSE 'income' END)
              AND NOT EXISTS (SELECT 1 FROM bank_account_mappings m
                              WHERE m.book_id = a.book_id AND m.ledger_account_id = a.id))",
        )
        .bind(&part.account_id)
        .bind(&money)
        .bind(book)
        .bind(side)
        .fetch_one(&mut *db)
        .await?;
        if !compatible {
            return Err(Error::Invalid(
                "Счёт книги не соответствует основанию погашения",
            ));
        }
        postings.push(PostingDraft {
            account_id: part.account_id.clone(),
            side,
            amount_minor: part.amount_minor,
        });
    }
    postings.push(PostingDraft {
        account_id: clearing,
        side: side.opposite(),
        amount_minor: settlement.available_payment_minor - settlement.remaining_payment_minor,
    });
    check_posting_accounts(db, book, &payment.paid_on, &postings).await?;
    let closed_period_ids = closed_period_ids(db, book, &payment.paid_on, &payment.paid_on).await?;
    Ok(SettlementBookPreview {
        settlement,
        accounting_date: payment.paid_on,
        postings,
        closed_period_ids,
    })
}

async fn record_recognition_parts(
    db: &mut SqliteConnection,
    draft: &SettlementRecognitionDraft,
    transaction: &str,
    allocations: &[String],
) -> Result<()> {
    for (line, part) in draft.classifications.iter().enumerate() {
        let line = i64::try_from(line).map_err(|_| Error::Invalid("Слишком много назначений"))?;
        let allocation = allocations
            .get(part.part_index)
            .ok_or(Error::Invalid("Часть погашения не найдена"))?;
        sqlx::query(
            "INSERT INTO settlement_recognition_parts(book_id, settlement_allocation_id, posting_id, currency_code)
             SELECT book_id, ?, id, currency_code FROM postings WHERE transaction_id = ? AND line_no = ?",
        ).bind(allocation).bind(transaction).bind(line).execute(&mut *db).await?;
    }
    Ok(())
}
