use super::{SqliteStore, new_id, timestamp};
use crate::application::{
    CounterpartyView, ObligationDraft, ObligationView, PaymentDraft, PaymentView, SettlementDraft,
    SettlementOutcome, SettlementPreview,
};
use crate::domain::economy::available_after;
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqliteExecutor};

const OBLIGATION: &str =
    "SELECT o.id, o.purchase_id, o.counterparty_id, o.direction, o.currency_code, o.principal_minor,
            o.revision, o.principal_minor - COALESCE((
                SELECT SUM(a.amount_minor) FROM settlement_allocations a
                WHERE a.obligation_id = o.id AND a.superseded_at IS NULL
            ),
            0) - COALESCE((SELECT SUM(u.amount_minor) FROM advance_uses u WHERE u.obligation_id = o.id), 0)
            AS remaining_minor FROM obligations o WHERE (?1 IS NULL OR o.id = ?1) ORDER BY o.id";

const PAYMENT: &str =
    "SELECT p.id, s.bank_entry_id, p.paid_on, p.direction, p.currency_code, p.amount_minor, p.revision,
            p.amount_minor - COALESCE((
                SELECT SUM(u.amount_minor) FROM payment_amount_uses u WHERE u.payment_id = p.id
            ), 0) AS remaining_minor
     FROM payments p LEFT JOIN bank_payment_sources s ON s.payment_id = p.id
     WHERE (?1 IS NULL OR p.id = ?1)
       AND NOT EXISTS (SELECT 1 FROM payment_aliases a WHERE a.alias_id = p.id)
     ORDER BY p.paid_on DESC, p.id";

impl SqliteStore {
    pub(crate) async fn insert_settlement_counterparty(&self, name: &str) -> Result<String> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = new_id();
        sqlx::query("INSERT INTO entities(id, kind) VALUES (?, 'counterparty')")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO counterparties(id, name) VALUES (?, ?)")
            .bind(&id)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub(crate) async fn settlement_counterparties(&self) -> Result<Vec<CounterpartyView>> {
        Ok(sqlx::query_as(
            "SELECT c.id, c.name FROM counterparties c JOIN entities e ON e.id = c.id
             WHERE e.archived_at IS NULL ORDER BY c.name, c.id",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn insert_obligation(&self, draft: ObligationDraft) -> Result<ObligationView> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(purchase_id) = &draft.purchase_id {
            let compatible: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM purchases WHERE id = ? AND currency_code = ? AND archived_at IS NULL)",
            ).bind(purchase_id).bind(&draft.currency_code).fetch_one(&mut *tx).await?;
            if !compatible {
                return Err(Error::Invalid(
                    "Покупка недоступна или её валюта не совпадает",
                ));
            }
        }
        let id = new_id();
        sqlx::query(
            "INSERT INTO obligations(id, purchase_id, counterparty_id, direction, currency_code, principal_minor)
             VALUES (?, ?, ?, ?, ?, ?)",
        ).bind(&id).bind(draft.purchase_id).bind(draft.counterparty_id).bind(draft.direction)
            .bind(draft.currency_code).bind(draft.amount_minor).execute(&mut *tx).await?;
        let view = read_obligation(&mut *tx, &id).await?;
        tx.commit().await?;
        Ok(view)
    }

    pub(crate) async fn obligation(&self, id: &str) -> Result<ObligationView> {
        read_obligation(&self.pool, id).await
    }

    pub(crate) async fn obligations(&self) -> Result<Vec<ObligationView>> {
        Ok(sqlx::query_as(OBLIGATION)
            .bind(Option::<&str>::None)
            .fetch_all(&self.pool)
            .await?)
    }

    pub(crate) async fn payments(&self) -> Result<Vec<PaymentView>> {
        Ok(sqlx::query_as(PAYMENT)
            .bind(Option::<&str>::None)
            .fetch_all(&self.pool)
            .await?)
    }

    pub(crate) async fn insert_payment(&self, draft: PaymentDraft) -> Result<PaymentView> {
        Ok(sqlx::query_as(
            "INSERT INTO payments(id, paid_on, direction, currency_code, amount_minor)
             VALUES (?, ?, ?, ?, ?)
             RETURNING id, NULL AS bank_entry_id, paid_on, direction, currency_code, amount_minor,
                       revision, amount_minor AS remaining_minor",
        )
        .bind(new_id())
        .bind(draft.paid_on)
        .bind(draft.direction)
        .bind(draft.currency_code)
        .bind(draft.amount_minor)
        .fetch_one(&self.pool)
        .await?)
    }

    pub(crate) async fn payment(&self, id: &str) -> Result<PaymentView> {
        let mut tx = self.pool.begin().await?;
        let canonical: Option<String> =
            sqlx::query_scalar("SELECT payment_id FROM payment_aliases WHERE alias_id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        let payment = read_payment(&mut *tx, canonical.as_deref().unwrap_or(id)).await?;
        tx.commit().await?;
        Ok(payment)
    }

    pub(crate) async fn preview_settlement(
        &self,
        id: &str,
        draft: &SettlementDraft,
    ) -> Result<SettlementPreview> {
        let mut tx = self.pool.begin().await?;
        let preview = repayment_preview(&mut tx, id, draft).await?;
        tx.commit().await?;
        Ok(preview)
    }

    pub(crate) async fn confirm_settlement(
        &self,
        id: &str,
        draft: SettlementDraft,
    ) -> Result<SettlementOutcome> {
        let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&(id, &draft))?));
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((kind, saved_hash, json)) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT command_kind, request_hash, result_json FROM command_outcomes WHERE command_id = ?",
        ).bind(&draft.command_id).fetch_optional(&mut *tx).await? {
            if kind != "confirm_settlement" || saved_hash != hash {
                return Err(Error::CommandIdConflict);
            }
            return Ok(serde_json::from_str(&json)?);
        }
        let result = apply_repayment(&mut tx, id, &draft).await?;
        sqlx::query(
            "INSERT INTO command_outcomes(command_id, command_kind, request_hash, result_json, committed_at)
             VALUES (?, 'confirm_settlement', ?, ?, ?)",
        ).bind(draft.command_id).bind(hash).bind(serde_json::to_string(&result)?)
            .bind(timestamp()).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(result)
    }
}

pub(super) async fn read_obligation<'a>(
    executor: impl SqliteExecutor<'a>,
    id: &str,
) -> Result<ObligationView> {
    sqlx::query_as(OBLIGATION)
        .bind(id)
        .fetch_optional(executor)
        .await?
        .ok_or(Error::Invalid("Обязательство не найдено"))
}

pub(super) async fn read_payment<'a>(
    executor: impl SqliteExecutor<'a>,
    id: &str,
) -> Result<PaymentView> {
    sqlx::query_as(PAYMENT)
        .bind(id)
        .fetch_optional(executor)
        .await?
        .ok_or(Error::Invalid("Платёж не найден"))
}

pub(super) fn check_revision(id: &str, expected: i64, current: i64) -> Result<()> {
    if expected != current {
        return Err(Error::RevisionConflict {
            entity_id: id.to_owned(),
            expected_revision: expected,
            current_revision: current,
        });
    }
    Ok(())
}

pub(super) async fn repayment_preview(
    db: &mut SqliteConnection,
    id: &str,
    draft: &SettlementDraft,
) -> Result<SettlementPreview> {
    let payment = read_payment(&mut *db, id).await?;
    check_revision(id, draft.payment_revision, payment.revision)?;
    let mut remaining = payment.remaining_minor;
    let mut obligations = Vec::with_capacity(draft.parts.len());
    for part in &draft.parts {
        let mut obligation = read_obligation(&mut *db, &part.obligation_id).await?;
        check_revision(
            &obligation.id,
            part.obligation_revision,
            obligation.revision,
        )?;
        if part
            .currency_code
            .as_ref()
            .is_some_and(|code| code != &payment.currency_code)
            || obligation.currency_code != payment.currency_code
            || obligation.direction.settlement_direction() != payment.direction
        {
            return Err(Error::Invalid(
                "Валюта или направление платежа не соответствуют обязательству",
            ));
        }
        remaining = available_after(remaining, part.amount_minor).ok_or_else(|| {
            Error::AllocationLimit {
                obligation: false,
                entity_id: id.to_owned(),
                available_minor: remaining,
                requested_minor: part.amount_minor,
                currency_code: payment.currency_code.clone(),
            }
        })?;
        obligation.remaining_minor = available_after(obligation.remaining_minor, part.amount_minor)
            .ok_or_else(|| Error::AllocationLimit {
                obligation: true,
                entity_id: obligation.id.clone(),
                available_minor: obligation.remaining_minor,
                requested_minor: part.amount_minor,
                currency_code: payment.currency_code.clone(),
            })?;
        obligations.push(obligation);
    }
    Ok(SettlementPreview {
        payment_id: id.to_owned(),
        payment_revision: payment.revision,
        available_payment_minor: payment.remaining_minor,
        remaining_payment_minor: remaining,
        obligations,
    })
}

pub(super) async fn apply_repayment(
    db: &mut SqliteConnection,
    id: &str,
    draft: &SettlementDraft,
) -> Result<SettlementOutcome> {
    let preview = repayment_preview(db, id, draft).await?;
    let mut allocation_ids = Vec::with_capacity(draft.parts.len());
    let mut obligations = preview.obligations;
    for (part, obligation) in draft.parts.iter().zip(&mut obligations) {
        let allocation_id = new_id();
        sqlx::query(
            "INSERT INTO settlement_allocations(id, payment_id, obligation_id, currency_code, amount_minor, confirmed_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        ).bind(&allocation_id).bind(id).bind(&obligation.id).bind(&obligation.currency_code)
            .bind(part.amount_minor).bind(timestamp()).execute(&mut *db).await?;
        obligation.revision = sqlx::query_scalar(
            "UPDATE obligations SET revision = revision + 1 WHERE id = ? RETURNING revision",
        )
        .bind(&obligation.id)
        .fetch_one(&mut *db)
        .await?;
        allocation_ids.push(allocation_id);
    }
    let payment_revision = sqlx::query_scalar(
        "UPDATE payments SET revision = revision + 1 WHERE id = ? RETURNING revision",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    Ok(SettlementOutcome {
        payment_id: id.to_owned(),
        payment_revision,
        remaining_payment_minor: preview.remaining_payment_minor,
        obligations,
        allocation_ids,
    })
}
