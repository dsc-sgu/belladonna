use super::{
    SqliteStore,
    bank::{bank_movement, post_bank_entry},
    ledger::{closed_period_ids, post_opening_balance},
    timestamp,
};
use crate::application::{
    AccountHistoryExtension, AccountHistoryPreview, AccountType, ExtendAccountHistoryDraft,
};
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn preview_account_history_extension(
        &self,
        id: &str,
        draft: &ExtendAccountHistoryDraft,
    ) -> Result<AccountHistoryPreview> {
        let mut tx = self.pool.begin().await?;
        let (_, preview) = history_plan(&mut tx, id, draft).await?;
        tx.commit().await?;
        Ok(preview)
    }

    pub(crate) async fn extend_account_history(
        &self,
        id: &str,
        draft: &ExtendAccountHistoryDraft,
    ) -> Result<AccountHistoryExtension> {
        let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&(id, draft))?));
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((kind, saved_hash, json)) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT command_kind, request_hash, result_json FROM command_outcomes WHERE command_id = ?",
        ).bind(&draft.command_id).fetch_optional(&mut *tx).await? {
            if kind != "extend_account_history" || saved_hash != hash {
                return Err(Error::CommandIdConflict);
            }
            return Ok(serde_json::from_str(&json)?);
        }
        let (account, preview) = history_plan(&mut tx, id, draft).await?;
        if !preview.closed_period_ids.is_empty() {
            return Err(Error::ClosedPeriods(preview.closed_period_ids));
        }
        let outcome = apply_history_extension(&mut tx, id, draft, account, preview).await?;
        sqlx::query(
            "INSERT INTO command_outcomes(command_id, command_kind, request_hash, result_json, committed_at)
             VALUES (?, 'extend_account_history', ?, ?, ?)",
        ).bind(&draft.command_id).bind(hash).bind(serde_json::to_string(&outcome)?)
            .bind(timestamp()).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(outcome)
    }
}

#[derive(sqlx::FromRow)]
struct HistoryAccount {
    book_id: String,
    account_type: AccountType,
    accounting_start_date: String,
    opening_transaction_id: Option<String>,
}

async fn history_plan(
    db: &mut SqliteConnection,
    id: &str,
    draft: &ExtendAccountHistoryDraft,
) -> Result<(HistoryAccount, AccountHistoryPreview)> {
    let account: HistoryAccount = sqlx::query_as(
        "SELECT book_id, account_type, accounting_start_date, opening_transaction_id
         FROM ledger_accounts WHERE id = ? AND account_type IN ('asset', 'liability')
           AND account_role IS NULL AND archived_at IS NULL AND accounting_start_date IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Invalid(
        "Действующий денежный счёт с датой начала не найден",
    ))?;
    if account.accounting_start_date != draft.expected_starts_on {
        return Err(Error::Invalid(
            "Дата начала учёта изменилась после открытия",
        ));
    }
    let previous_opening_minor: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(CASE WHEN side = ? THEN amount_minor ELSE -amount_minor END), 0)
         FROM postings WHERE account_id = ? AND transaction_id = ?",
    )
    .bind(account.account_type.normal_side())
    .bind(id)
    .bind(&account.opening_transaction_id)
    .fetch_one(&mut *db)
    .await?;
    let mut new_opening = i128::from(previous_opening_minor);
    for entry in &draft.bank_entry_ids {
        let movement = bank_movement(db, &account.book_id, entry).await?;
        if movement.ledger_account_id != id
            || movement.accounting_date < draft.starts_on
            || movement.accounting_date >= draft.expected_starts_on
        {
            return Err(Error::Invalid(
                "Строка выписки не относится к счёту и добавляемому интервалу",
            ));
        }
        let posted: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bank_posting_links WHERE book_id = ? AND bank_entry_id = ?)",
        ).bind(&account.book_id).bind(entry).fetch_one(&mut *db).await?;
        if posted {
            return Err(Error::Invalid("Строка выписки уже проведена в книге"));
        }
        let delta = i128::from(movement.signed_amount_minor);
        match account.account_type.normal_side() {
            crate::application::PostingSide::Debit => new_opening -= delta,
            crate::application::PostingSide::Credit => new_opening += delta,
        }
    }
    let new_opening_minor = i64::try_from(new_opening)
        .ok()
        .filter(|value| *value != i64::MIN)
        .ok_or(Error::Invalid("Переполнение начального остатка"))?;
    let closed_period_ids = closed_period_ids(
        db,
        &account.book_id,
        &draft.starts_on,
        &draft.expected_starts_on,
    )
    .await?;
    Ok((
        account,
        AccountHistoryPreview {
            previous_opening_minor,
            new_opening_minor,
            closed_period_ids,
        },
    ))
}

async fn apply_history_extension(
    db: &mut SqliteConnection,
    account_id: &str,
    draft: &ExtendAccountHistoryDraft,
    account: HistoryAccount,
    preview: AccountHistoryPreview,
) -> Result<AccountHistoryExtension> {
    sqlx::query("UPDATE ledger_accounts SET accounting_start_date = ? WHERE id = ?")
        .bind(&draft.starts_on)
        .bind(account_id)
        .execute(&mut *db)
        .await?;
    let opening_transaction_id = post_opening_balance(
        db,
        &account.book_id,
        account_id,
        &draft.starts_on,
        account.account_type,
        preview.new_opening_minor,
        "Начальный остаток",
    )
    .await?;
    let opening_reversal_id = post_opening_balance(
        db,
        &account.book_id,
        account_id,
        &draft.expected_starts_on,
        account.account_type,
        -preview.previous_opening_minor,
        "Сторно прежнего начального остатка",
    )
    .await?;
    sqlx::query("UPDATE ledger_accounts SET opening_transaction_id = ? WHERE id = ?")
        .bind(&opening_transaction_id)
        .bind(account_id)
        .execute(&mut *db)
        .await?;
    let mut bank_transaction_ids = Vec::with_capacity(draft.bank_entry_ids.len());
    for entry in &draft.bank_entry_ids {
        bank_transaction_ids.push(post_bank_entry(db, &account.book_id, entry).await?);
    }
    Ok(AccountHistoryExtension {
        preview,
        previous_opening_transaction_id: account.opening_transaction_id,
        opening_transaction_id,
        opening_reversal_id,
        bank_transaction_ids,
    })
}
