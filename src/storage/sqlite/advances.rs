use super::{
    SqliteStore,
    command_outcomes::CommandOutcome,
    new_id,
    settlement::{check_revision, read_obligation, read_payment},
};
use crate::application::{
    AdvanceApplicationDraft, AdvanceOutcome, AdvanceRefundDraft, AdvanceReserveDraft, AdvanceView,
    PaymentView,
};
use crate::{Error, Result};
use sqlx::{SqliteConnection, SqliteExecutor};

const ADVANCE: &str = "SELECT a.id, a.payment_id, a.counterparty_id, p.direction, p.paid_on,
                a.currency_code, a.amount_minor, a.revision,
                a.amount_minor - COALESCE((
                    SELECT SUM(u.amount_minor) FROM advance_uses u WHERE u.advance_id = a.id
                ), 0) AS remaining_minor
         FROM payment_advances a JOIN payments p ON p.id = a.payment_id WHERE (?1 IS NULL OR a.id = ?1)
         ORDER BY p.paid_on DESC, a.id";

impl SqliteStore {
    pub(crate) async fn advances(&self) -> Result<Vec<AdvanceView>> {
        Ok(sqlx::query_as(ADVANCE)
            .bind(Option::<&str>::None)
            .fetch_all(&self.pool)
            .await?)
    }

    pub(crate) async fn advance(&self, id: &str) -> Result<AdvanceView> {
        read_advance(&self.pool, id).await
    }

    pub(crate) async fn reserve_advance(
        &self,
        id: &str,
        draft: &AdvanceReserveDraft,
    ) -> Result<AdvanceView> {
        let command = CommandOutcome::new(&draft.command_id, "reserve_advance", &(id, draft))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let payment = read_payment(&mut *tx, id).await?;
        check_payment(&payment, draft.payment_revision, draft.amount_minor)?;
        let advance = new_id();
        sqlx::query(
            "INSERT INTO payment_advances(id, payment_id, counterparty_id, currency_code, amount_minor)
             VALUES (?, ?, ?, ?, ?)",
        ).bind(&advance).bind(id).bind(&draft.counterparty_id).bind(&payment.currency_code)
            .bind(draft.amount_minor).execute(&mut *tx).await?;
        sqlx::query("UPDATE payments SET revision = revision + 1 WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let result = read_advance(&mut *tx, &advance).await?;
        command.save(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }

    pub(crate) async fn apply_advance(
        &self,
        id: &str,
        draft: &AdvanceApplicationDraft,
    ) -> Result<AdvanceOutcome> {
        let command = CommandOutcome::new(&draft.command_id, "apply_advance", &(id, draft))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let advance = read_advance(&mut *tx, id).await?;
        check_advance(
            &advance,
            draft.advance_revision,
            draft.amount_minor,
            &draft.applied_on,
        )?;
        let obligation = read_obligation(&mut *tx, &draft.obligation_id).await?;
        check_revision(
            &obligation.id,
            draft.obligation_revision,
            obligation.revision,
        )?;
        if obligation.currency_code != advance.currency_code
            || obligation.counterparty_id != advance.counterparty_id
            || obligation.direction.settlement_direction() != advance.direction
        {
            return Err(Error::Invalid(
                "Аванс и обязательство должны иметь общего контрагента, валюту и совместимое направление",
            ));
        }
        if draft.amount_minor > obligation.remaining_minor {
            return Err(Error::AllocationLimit {
                obligation: true,
                entity_id: obligation.id,
                available_minor: obligation.remaining_minor,
                requested_minor: draft.amount_minor,
                currency_code: obligation.currency_code,
            });
        }
        let allocation_id = use_advance(
            &mut tx,
            &advance,
            Some(&draft.obligation_id),
            None,
            draft.amount_minor,
            &draft.applied_on,
        )
        .await?;
        sqlx::query("UPDATE obligations SET revision = revision + 1 WHERE id = ?")
            .bind(&draft.obligation_id)
            .execute(&mut *tx)
            .await?;
        let result = AdvanceOutcome {
            advance: read_advance(&mut *tx, id).await?,
            obligation: Some(read_obligation(&mut *tx, &draft.obligation_id).await?),
            allocation_id,
        };
        command.save(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }

    pub(crate) async fn refund_advance(
        &self,
        id: &str,
        draft: &AdvanceRefundDraft,
    ) -> Result<AdvanceOutcome> {
        let command = CommandOutcome::new(&draft.command_id, "refund_advance", &(id, draft))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let advance = read_advance(&mut *tx, id).await?;
        let refund = read_payment(&mut *tx, &draft.refund_payment_id).await?;
        check_advance(
            &advance,
            draft.advance_revision,
            draft.amount_minor,
            &refund.paid_on,
        )?;
        check_payment(&refund, draft.refund_payment_revision, draft.amount_minor)?;
        if refund.currency_code != advance.currency_code || refund.direction == advance.direction {
            return Err(Error::Invalid(
                "Для возврата нужен обратный платёж в валюте аванса",
            ));
        }
        let allocation_id = use_advance(
            &mut tx,
            &advance,
            None,
            Some(&refund.id),
            draft.amount_minor,
            &refund.paid_on,
        )
        .await?;
        sqlx::query("UPDATE payments SET revision = revision + 1 WHERE id = ?")
            .bind(&refund.id)
            .execute(&mut *tx)
            .await?;
        let result = AdvanceOutcome {
            advance: read_advance(&mut *tx, id).await?,
            obligation: None,
            allocation_id,
        };
        command.save(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
}

async fn read_advance<'a>(db: impl SqliteExecutor<'a>, id: &str) -> Result<AdvanceView> {
    sqlx::query_as(ADVANCE)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Invalid("Аванс не найден"))
}

fn check_payment(payment: &PaymentView, revision: i64, amount: i64) -> Result<()> {
    check_revision(&payment.id, revision, payment.revision)?;
    if amount > payment.remaining_minor {
        return Err(Error::AllocationLimit {
            obligation: false,
            entity_id: payment.id.clone(),
            available_minor: payment.remaining_minor,
            requested_minor: amount,
            currency_code: payment.currency_code.clone(),
        });
    }
    Ok(())
}

fn check_advance(
    advance: &AdvanceView,
    revision: i64,
    amount: i64,
    applied_on: &str,
) -> Result<()> {
    check_revision(&advance.id, revision, advance.revision)?;
    if amount > advance.remaining_minor || applied_on < advance.paid_on.as_str() {
        return Err(Error::Invalid(
            "Проверьте доступный остаток аванса и дату исходного платежа",
        ));
    }
    Ok(())
}

async fn use_advance(
    db: &mut SqliteConnection,
    advance: &AdvanceView,
    obligation: Option<&str>,
    refund: Option<&str>,
    amount: i64,
    date: &str,
) -> Result<String> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO advance_uses(id, advance_id, currency_code, obligation_id, refund_payment_id, amount_minor, applied_on)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    ).bind(&id).bind(&advance.id).bind(&advance.currency_code).bind(obligation).bind(refund)
        .bind(amount).bind(date).execute(&mut *db).await?;
    sqlx::query("UPDATE payment_advances SET revision = revision + 1 WHERE id = ?")
        .bind(&advance.id)
        .execute(db)
        .await?;
    Ok(id)
}
