use super::{
    SqliteStore,
    bank::clearing_account,
    command_outcomes::CommandOutcome,
    ledger::post_transaction,
    settlement::{check_revision, read_payment},
};
use crate::application::{
    ManualPaymentPostingDraft, PaymentDirection, PaymentFunding, PostingDraft, PostingSide,
};
use crate::{Error, Result};
use sqlx::{SqliteConnection, SqliteExecutor};

impl SqliteStore {
    pub(crate) async fn payment_funding(&self, id: &str) -> Result<Option<PaymentFunding>> {
        read_funding(&self.pool, id).await
    }

    pub(crate) async fn set_payment_funding(
        &self,
        id: &str,
        expected_revision: i64,
        funding: &PaymentFunding,
    ) -> Result<i64> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let payment = read_payment(&mut *tx, id).await?;
        check_revision(id, expected_revision, payment.revision)?;
        check_not_posted(&mut tx, id).await?;
        let (kind, wallet, bank, third_party) = match funding {
            PaymentFunding::Cash => ("cash", None, None, None),
            PaymentFunding::Wallet { wallet_name } => ("wallet", Some(wallet_name), None, None),
            PaymentFunding::Bank { bank_account_id } => ("bank", None, Some(bank_account_id), None),
            PaymentFunding::ThirdParty { counterparty_id } => {
                ("third_party", None, None, Some(counterparty_id))
            }
        };
        sqlx::query(
            "INSERT INTO payment_funding_sources(payment_id, kind, wallet_name, bank_account_id, counterparty_id)
             VALUES (?, ?, ?, ?, ?) ON CONFLICT(payment_id) DO UPDATE SET kind = excluded.kind,
                wallet_name = excluded.wallet_name, bank_account_id = excluded.bank_account_id,
                counterparty_id = excluded.counterparty_id",
        ).bind(id).bind(kind).bind(wallet).bind(bank).bind(third_party).execute(&mut *tx).await?;
        let revision = bump_revision(&mut tx, id).await?;
        tx.commit().await?;
        Ok(revision)
    }

    pub(crate) async fn post_manual_payment(
        &self,
        book: &str,
        payment: &str,
        draft: &ManualPaymentPostingDraft,
    ) -> Result<String> {
        let command = CommandOutcome::new(
            &draft.command_id,
            "post_manual_payment",
            &(book, payment, draft),
        )?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let result = post_payment(&mut tx, book, payment, draft).await?;
        command.save(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
}

async fn read_funding<'a>(db: impl SqliteExecutor<'a>, id: &str) -> Result<Option<PaymentFunding>> {
    let source = sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<String>)>(
        "SELECT kind, wallet_name, bank_account_id, counterparty_id FROM payment_funding_sources WHERE payment_id = ?",
    ).bind(id).fetch_optional(db).await?;
    source
        .map(
            |(kind, wallet, bank, party)| match (kind.as_str(), wallet, bank, party) {
                ("cash", None, None, None) => Ok(PaymentFunding::Cash),
                ("wallet", Some(wallet_name), None, None) => {
                    Ok(PaymentFunding::Wallet { wallet_name })
                }
                ("bank", None, Some(bank_account_id), None) => {
                    Ok(PaymentFunding::Bank { bank_account_id })
                }
                ("third_party", None, None, Some(counterparty_id)) => {
                    Ok(PaymentFunding::ThirdParty { counterparty_id })
                }
                _ => Err(Error::Invalid("Неизвестный источник средств")),
            },
        )
        .transpose()
}

async fn check_not_posted(db: &mut SqliteConnection, id: &str) -> Result<()> {
    let posted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM manual_payment_postings WHERE payment_id = ?1
                       UNION ALL SELECT 1 FROM bank_payment_sources WHERE payment_id = ?1)",
    )
    .bind(id)
    .fetch_one(db)
    .await?;
    if posted {
        return Err(Error::Invalid("Денежная сторона платежа уже проведена"));
    }
    Ok(())
}

async fn bump_revision(db: &mut SqliteConnection, id: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "UPDATE payments SET revision = revision + 1 WHERE id = ? RETURNING revision",
    )
    .bind(id)
    .fetch_one(db)
    .await?)
}

async fn check_money_account(
    db: &mut SqliteConnection,
    book: &str,
    account: &str,
    currency: &str,
    funding: PaymentFunding,
) -> Result<()> {
    let bank = match funding {
        PaymentFunding::Bank { bank_account_id } => Some(bank_account_id),
        PaymentFunding::Cash | PaymentFunding::Wallet { .. } => None,
        PaymentFunding::ThirdParty { .. } => {
            return Err(Error::Invalid(
                "Средства другого лица не проводятся по собственному денежному счёту",
            ));
        }
    };
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ledger_accounts a WHERE a.id = ?1 AND a.book_id = ?2
          AND a.currency_code = ?3 AND a.account_role IS NULL AND a.account_type IN ('asset', 'liability')
          AND ((?4 IS NULL AND NOT EXISTS (
                 SELECT 1 FROM bank_account_mappings m WHERE m.book_id = a.book_id AND m.ledger_account_id = a.id))
               OR EXISTS (SELECT 1 FROM bank_account_mappings m WHERE m.book_id = a.book_id
                          AND m.ledger_account_id = a.id AND m.bank_account_id = ?4)))",
    ).bind(account).bind(book).bind(currency).bind(bank).fetch_one(db).await?;
    if !valid {
        return Err(Error::Invalid(
            "Счёт книги не соответствует денежному инструменту",
        ));
    }
    Ok(())
}

async fn post_payment(
    db: &mut SqliteConnection,
    book: &str,
    id: &str,
    draft: &ManualPaymentPostingDraft,
) -> Result<String> {
    let payment = read_payment(&mut *db, id).await?;
    check_revision(id, draft.expected_revision, payment.revision)?;
    check_not_posted(db, id).await?;
    let funding = read_funding(&mut *db, id)
        .await?
        .ok_or(Error::Invalid("Сначала укажите источник средств платежа"))?;
    check_money_account(
        db,
        book,
        &draft.money_account_id,
        &payment.currency_code,
        funding,
    )
    .await?;
    let money_side = match payment.direction {
        PaymentDirection::Outgoing => PostingSide::Credit,
        PaymentDirection::Incoming => PostingSide::Debit,
    };
    let mut remaining = payment.remaining_minor;
    let mut postings = vec![PostingDraft {
        account_id: draft.money_account_id.clone(),
        side: money_side,
        amount_minor: payment.amount_minor,
    }];
    for part in &draft.parts {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ledger_accounts a WHERE a.id = ?1 AND a.id <> ?2
              AND a.book_id = ?3 AND a.account_role IS NULL
              AND (a.account_type IN ('asset', 'liability')
                   OR a.account_type = CASE ?4 WHEN 'credit' THEN 'expense' ELSE 'income' END)
              AND NOT EXISTS (SELECT 1 FROM bank_account_mappings m
                              WHERE m.book_id = a.book_id AND m.ledger_account_id = a.id))",
        )
        .bind(&part.account_id)
        .bind(&draft.money_account_id)
        .bind(book)
        .bind(money_side)
        .fetch_one(&mut *db)
        .await?;
        if !valid {
            return Err(Error::Invalid(
                "Счёт не подходит для назначения ручного платежа",
            ));
        }
        remaining = remaining
            .checked_sub(part.amount_minor)
            .filter(|value| *value >= 0)
            .ok_or(Error::Invalid(
                "Назначения превышают свободную сумму платежа",
            ))?;
        postings.push(PostingDraft {
            account_id: part.account_id.clone(),
            side: money_side.opposite(),
            amount_minor: part.amount_minor,
        });
    }
    let designated = payment.remaining_minor - remaining;
    if designated < payment.amount_minor {
        postings.push(PostingDraft {
            account_id: clearing_account(db, book).await?,
            side: money_side.opposite(),
            amount_minor: payment.amount_minor - designated,
        });
    }
    let transaction = post_transaction(
        db,
        book,
        &payment.paid_on,
        "manual",
        "Ручной платёж",
        &postings,
    )
    .await?;
    sqlx::query(
        "INSERT INTO manual_payment_postings(payment_id, book_id, transaction_id, currency_code, designated_minor)
         VALUES (?, ?, ?, ?, ?)",
    ).bind(id).bind(book).bind(&transaction).bind(&payment.currency_code)
        .bind(designated).execute(&mut *db).await?;
    bump_revision(db, id).await?;
    Ok(transaction)
}
