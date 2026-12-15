use super::{SqliteStore, new_id, timestamp};
use crate::application::WriteDriver;
use crate::application::delivery::{Operation, Plan};
use crate::application::sync::SelectedConnection;
use crate::{Error, Result};
use serde_json::Value;
use sqlx::{Sqlite, Transaction};

const SELECT_PENDING: &str = "SELECT id, destination_scope, config_revision,
    from_change_seq, through_change_seq, batch_kind
    FROM delivery_plans WHERE connection_id = ? AND state = 'pending'";

impl SqliteStore {
    pub(crate) async fn pending_plan(&self, destination: &str) -> Result<Option<Plan>> {
        Ok(sqlx::query_as(SELECT_PENDING)
            .bind(destination)
            .fetch_optional(&self.pool)
            .await?)
    }

    pub(crate) async fn supersede_rejected_plan(
        &self,
        connection: &SelectedConnection,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE delivery_plans AS p SET state = 'superseded', finished_at = ?
             WHERE state = 'pending' AND connection_id = ? AND config_revision <> ?
               AND EXISTS (SELECT 1 FROM delivery_operations WHERE plan_id = p.id AND state = 'failed')
               AND NOT EXISTS (
                 SELECT 1 FROM delivery_operations WHERE plan_id = p.id AND state IN ('in_flight', 'unknown')
               )"
        ).bind(timestamp()).bind(&connection.id).bind(connection.config_revision)
            .execute(&self.pool).await?;
        Ok(())
    }

    pub(crate) async fn prepare_plan(
        &self,
        connection: &SelectedConnection,
        writer: &dyn WriteDriver,
    ) -> Result<Option<Plan>> {
        let scope = connection.external_scope_id.as_ref().ok_or(Error::Invalid(
            "Для назначения требуется подтверждённая область",
        ))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let checkpoint: Option<Option<i64>> = sqlx::query_scalar(
            "SELECT last_change_seq FROM destination_checkpoints WHERE connection_id = ? AND snapshot_completed = 1"
        ).bind(&connection.id).fetch_optional(&mut *tx).await?;
        let latest: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(seq) FROM change_log WHERE destination_connection_id IS NULL OR destination_connection_id = ?"
        ).bind(&connection.id).fetch_one(&mut *tx)
            .await?;
        if checkpoint.is_some_and(|checkpoint| checkpoint >= latest) {
            tx.commit().await?;
            return Ok(None);
        }

        let plan = Plan {
            id: new_id(),
            destination_scope: scope.clone(),
            config_revision: connection.config_revision,
            from_change_seq: checkpoint.flatten(),
            through_change_seq: latest,
            batch_kind: if checkpoint.is_some() {
                "changes"
            } else {
                "snapshot"
            }
            .to_owned(),
        };
        let snapshot = serde_json::to_value(Self::snapshot(&mut tx).await?)?;
        #[cfg(feature = "anytype")]
        let snapshot = if connection.provider_key == "anytype" {
            let mut snapshot = snapshot;
            super::anytype::populate_plan_projection(
                &mut tx,
                &connection.id,
                plan.from_change_seq,
                plan.batch_kind == "snapshot",
                plan.through_change_seq,
                &mut snapshot,
            )
            .await?;
            snapshot
        } else {
            snapshot
        };
        let operations = writer.prepare(&snapshot);
        insert_plan(&mut tx, &connection.id, &plan, &operations).await?;
        tx.commit().await?;
        Ok(Some(plan))
    }

    pub(crate) async fn operations(&self, plan: &str) -> Result<Vec<Operation>> {
        Ok(sqlx::query_as(
            "SELECT operation_key AS key, state, payload_json, request_json, ack_json,
                    retry_authorized_at IS NOT NULL AS retry_authorized
             FROM delivery_operations WHERE plan_id = ? ORDER BY ordinal",
        )
        .bind(plan)
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn mark_in_flight(&self, key: &str, request: &Value) -> Result<()> {
        sqlx::query(
            "UPDATE delivery_operations SET state = 'in_flight', request_json = ?, updated_at = ?, retry_authorized_at = NULL
             WHERE operation_key = ? AND state <> 'confirmed'",
        )
        .bind(request.to_string())
        .bind(timestamp())
        .bind(key)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn confirm_operation(
        &self,
        connection: &str,
        key: &str,
        ack: &Value,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = sqlx::query(
            "UPDATE delivery_operations SET state = 'confirmed', ack_json = ?, updated_at = ?
             WHERE operation_key = ? AND state IN ('in_flight', 'unknown')
               AND plan_id IN (SELECT id FROM delivery_plans WHERE connection_id = ?)",
        )
        .bind(ack.to_string())
        .bind(timestamp())
        .bind(key)
        .bind(connection)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            tx.rollback().await?;
            return Err(Error::Invalid("Состояние операции отправки изменилось"));
        }
        #[cfg(feature = "anytype")]
        if sqlx::query_scalar::<_, bool>(
            "SELECT provider_key = 'anytype' FROM connections WHERE id = ?",
        )
        .bind(connection)
        .fetch_one(&mut *tx)
        .await?
        {
            Self::record_anytype_binding(&mut tx, connection, ack).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn mark_unconfirmed(
        &self,
        key: &str,
        state: &str,
        diagnostic: Option<&Value>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE delivery_operations SET state = ?, updated_at = ?, diagnostic_json = COALESCE(?, diagnostic_json)
             WHERE operation_key = ? AND state = 'in_flight'",
        )
        .bind(state)
        .bind(timestamp())
        .bind(diagnostic.map(Value::to_string))
        .bind(key)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    #[cfg(feature = "anytype")]
    pub(crate) async fn anytype_delivery_details(&self, connection: &str) -> Result<Value> {
        let result: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(
            "SELECT json_object(
                'plan_id', p.id, 'operation_key', d.operation_key, 'ordinal', d.ordinal,
                'connection_name', c.name, 'scope', p.destination_scope, 'state', d.state,
                'retry_authorized_at', d.retry_authorized_at,
                'revision', p.config_revision, 'request', json(COALESCE(d.request_json, d.payload_json)),
                'diagnostic', json(d.diagnostic_json),
                'receipt', CASE WHEN r.id IS NOT NULL THEN json_object(
                    'date', r.occurred_at, 'total_cents', r.reported_total_cents,
                    'seller', json_extract(r.seller_json, '$.name'),
                    'drive', f.drive_number, 'document', f.document_number, 'sign', f.fiscal_sign
                ) END, 'expense_title', e.title)
             FROM delivery_operations d JOIN delivery_plans p ON p.id = d.plan_id
             JOIN connections c ON c.id = p.connection_id
             LEFT JOIN receipts r ON r.id = json_extract(d.payload_json, '$.entity')
             LEFT JOIN receipt_fiscal_ids f ON f.receipt_id = r.id
             LEFT JOIN expenses e ON e.id = json_extract(d.payload_json, '$.entity')
             WHERE p.connection_id = ? AND c.provider_key = 'anytype' AND p.state = 'pending'
               AND d.state IN ('unknown', 'failed', 'in_flight')
             ORDER BY d.ordinal LIMIT 1",
        )
        .bind(connection)
        .fetch_optional(&self.pool)
        .await?;
        Ok(result.map_or(Value::Null, |row| row.0))
    }

    #[cfg(feature = "anytype")]
    pub(crate) async fn authorize_anytype_create_retry(&self, key: &str) -> Result<()> {
        let updated = sqlx::query(
            "UPDATE delivery_operations SET retry_authorized_at = ?
             WHERE operation_key = ? AND state = 'unknown' AND retry_authorized_at IS NULL
               AND json_type(request_json, '$.external_id') = 'null'
               AND json_extract(request_json, '$.archive') = 0
               AND EXISTS (
                   SELECT 1 FROM delivery_plans p JOIN connections c ON c.id = p.connection_id
                   WHERE p.id = delivery_operations.plan_id AND p.state = 'pending'
                     AND c.provider_key = 'anytype' AND c.removed_at IS NULL
                     AND c.external_scope_id = p.destination_scope
               )",
        )
        .bind(timestamp())
        .bind(key)
        .execute(&self.pool)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(Error::Invalid(
                "Операция уже изменилась или повтор недоступен",
            ));
        }
        Ok(())
    }

    pub(crate) async fn complete_plan(
        &self,
        connection: &SelectedConnection,
        plan: &Plan,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let plan_rows = sqlx::query(
            "UPDATE delivery_plans SET state = 'completed', finished_at = ?
             WHERE id = ? AND state = 'pending' AND NOT EXISTS (
                 SELECT 1 FROM delivery_operations WHERE plan_id = ? AND state <> 'confirmed'
             )",
        )
        .bind(timestamp())
        .bind(&plan.id)
        .bind(&plan.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let checkpoint_rows = sqlx::query(
            "INSERT INTO destination_checkpoints(connection_id, snapshot_completed, last_change_seq)
             VALUES (?, 1, ?)
             ON CONFLICT(connection_id) DO UPDATE SET snapshot_completed = 1, last_change_seq = excluded.last_change_seq
             WHERE last_change_seq IS ?",
        ).bind(&connection.id).bind(plan.through_change_seq).bind(plan.from_change_seq)
            .execute(&mut *tx).await?.rows_affected();
        if (plan_rows, checkpoint_rows) != (1, 1) {
            tx.rollback().await?;
            return Err(Error::Invalid("Позиция назначения изменилась"));
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn insert_plan(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    plan: &Plan,
    operations: &[Value],
) -> Result<()> {
    sqlx::query(
        "INSERT INTO delivery_plans(id, connection_id, destination_scope, config_revision,
             from_change_seq, through_change_seq, batch_kind, state, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
    )
    .bind(&plan.id)
    .bind(id)
    .bind(&plan.destination_scope)
    .bind(plan.config_revision)
    .bind(plan.from_change_seq)
    .bind(plan.through_change_seq)
    .bind(&plan.batch_kind)
    .bind(timestamp())
    .execute(&mut **tx)
    .await?;
    for (index, operation) in operations.iter().enumerate() {
        let ordinal = i64::try_from(index + 1)
            .map_err(|_| Error::Invalid("Слишком много операций отправки"))?;
        sqlx::query(
            "INSERT INTO delivery_operations(operation_key, plan_id, ordinal, state, payload_json, updated_at)
             VALUES (?, ?, ?, 'queued', ?, ?)",
        ).bind(new_id()).bind(&plan.id).bind(ordinal).bind(operation.to_string()).bind(timestamp())
            .execute(&mut **tx).await?;
    }
    Ok(())
}
