use super::{
    SqliteStore,
    command_outcomes::CommandOutcome,
    ledger::{check_posting_accounts, closed_period_ids, post_transaction},
    settlement::{apply_repayment, check_revision, read_payment, repayment_preview},
};
use crate::application::{
    ConfirmedSettlementPart, ConfirmedSettlementRecognitionDraft, PaymentDirection, PaymentView,
    PostingDraft, PostingSide, RecognitionPreview, SettlementBookOutcome, SettlementBookPreview,
    SettlementDraft, SettlementRecognitionDraft,
};
use crate::{Error, Result};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn confirmed_settlement_parts(
        &self,
        payment: &str,
    ) -> Result<Vec<ConfirmedSettlementPart>> {
        let mut tx = self.pool.begin().await?;
        read_payment(&mut *tx, payment).await?;
        let parts = sqlx::query_as(
            "SELECT id, obligation_id, amount_minor FROM settlement_allocations
             WHERE payment_id = ? AND superseded_at IS NULL ORDER BY confirmed_at, id",
        )
        .bind(payment)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(parts)
    }

    pub(crate) async fn preview_recognition(
        &self,
        payment: &str,
        draft: &ConfirmedSettlementRecognitionDraft,
    ) -> Result<RecognitionPreview> {
        let mut tx = self.pool.begin().await?;
        let result = confirmed_recognition_plan(&mut tx, payment, draft).await?;
        tx.commit().await?;
        Ok(result)
    }

    pub(crate) async fn apply_recognition(
        &self,
        payment: &str,
        draft: &ConfirmedSettlementRecognitionDraft,
    ) -> Result<String> {
        let command =
            CommandOutcome::new(&draft.command_id, "recognize_settlement", &(payment, draft))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let preview = confirmed_recognition_plan(&mut tx, payment, draft).await?;
        let id = post_transaction(
            &mut tx,
            &draft.recognition.book_id,
            &preview.accounting_date,
            "manual",
            "Признание погашения",
            &preview.postings,
        )
        .await?;
        record_recognition_parts(&mut tx, &draft.recognition, &id, &draft.allocation_ids).await?;
        command.save(&mut tx, &id).await?;
        tx.commit().await?;
        Ok(id)
    }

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
    let amount = settlement.available_payment_minor - settlement.remaining_payment_minor;
    let preview = recognition_postings(db, &payment, recognition, amount).await?;
    Ok(SettlementBookPreview {
        settlement,
        accounting_date: preview.accounting_date,
        postings: preview.postings,
        closed_period_ids: preview.closed_period_ids,
    })
}

async fn confirmed_recognition_plan(
    db: &mut SqliteConnection,
    id: &str,
    draft: &ConfirmedSettlementRecognitionDraft,
) -> Result<RecognitionPreview> {
    let payment = read_payment(&mut *db, id).await?;
    check_revision(id, draft.payment_revision, payment.revision)?;
    let amounts: Vec<i64> = sqlx::query_scalar(
        "SELECT a.amount_minor FROM json_each(?1) ids
         JOIN settlement_allocations a ON a.id = ids.value
         WHERE a.payment_id = ?2 AND a.superseded_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM settlement_recognition_parts p
                           WHERE p.book_id = ?3 AND p.settlement_allocation_id = a.id)
         ORDER BY ids.key",
    )
    .bind(serde_json::to_string(&draft.allocation_ids)?)
    .bind(id)
    .bind(&draft.recognition.book_id)
    .fetch_all(&mut *db)
    .await?;
    if amounts.len() != draft.allocation_ids.len() {
        return Err(Error::Invalid(
            "Часть погашения недоступна или уже признана в этой книге",
        ));
    }
    draft.recognition.check_amounts(amounts.iter().copied())?;
    let amount = amounts
        .into_iter()
        .try_fold(0_i64, i64::checked_add)
        .ok_or(Error::Invalid("Переполнение суммы признания"))?;
    recognition_postings(db, &payment, &draft.recognition, amount).await
}

async fn recognition_postings(
    db: &mut SqliteConnection,
    payment: &PaymentView,
    recognition: &SettlementRecognitionDraft,
    amount: i64,
) -> Result<RecognitionPreview> {
    let book = &recognition.book_id;
    let (clearing, money) = payment_clearing_accounts(db, &payment.id, book).await?;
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
        amount_minor: amount,
    });
    check_posting_accounts(db, book, &payment.paid_on, &postings).await?;
    let closed_period_ids = closed_period_ids(db, book, &payment.paid_on, &payment.paid_on).await?;
    Ok(RecognitionPreview {
        accounting_date: payment.paid_on.clone(),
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
