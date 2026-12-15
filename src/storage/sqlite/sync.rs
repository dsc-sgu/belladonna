use super::{SqliteStore, new_id, timestamp};
use crate::application::sync::{ConnectionResult, RunStatus, SelectedConnection};
use crate::{Error, Result};
use sqlx::{Sqlite, Transaction};

impl SqliteStore {
    pub(crate) async fn prepare_run(&self) -> Result<(String, Vec<SelectedConnection>)> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        recover_run(&mut tx).await?;
        tx.commit().await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let selected: Vec<SelectedConnection> = sqlx::query_as(
            "SELECT id, provider_key, external_scope_id, read_enabled, write_enabled,
                    config_revision, settings_json, credential_ref
             FROM connections WHERE selected = 1 AND removed_at IS NULL
               AND (? OR provider_key <> 'anytype') ORDER BY name, id",
        )
        .bind(cfg!(feature = "anytype"))
        .fetch_all(&mut *tx)
        .await?;
        if selected.is_empty() {
            tx.rollback().await?;
            return Err(Error::Invalid("Выберите хотя бы одно подключение"));
        }
        let id = new_id();
        sqlx::query(
            "INSERT INTO sync_runs(id, state, phase, started_at) VALUES (?, 'running', 'read', ?)",
        )
        .bind(&id)
        .bind(timestamp())
        .execute(&mut *tx)
        .await?;
        for connection in &selected {
            sqlx::query(
                "INSERT INTO sync_run_connections(run_id, connection_id, config_snapshot_json, read_status, write_status)
                 VALUES (?, ?, ?, ?, ?)",
            ).bind(&id).bind(&connection.id).bind(serde_json::to_string(connection)?)
                .bind(connection.read_enabled.then_some("pending"))
                .bind(connection.write_enabled.then_some("pending"))
                .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok((id, selected))
    }

    pub(crate) async fn active_run_id(&self) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT id FROM sync_runs WHERE state = 'running'")
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    pub(crate) async fn load_run(&self, id: Option<&str>) -> Result<Option<RunStatus>> {
        let mut tx = self.pool.begin().await?;
        let run: Option<(String, String, String)> = sqlx::query_as(
            "SELECT id, state, phase FROM sync_runs WHERE (?1 IS NULL OR id = ?1)
             ORDER BY started_at DESC, rowid DESC LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((run_id, state, phase)) = run else {
            return Ok(None);
        };
        let connections: Vec<ConnectionResult> = sqlx::query_as(
            "SELECT connection_id, read_status, write_status, error_json AS error
             FROM sync_run_connections WHERE run_id = ? ORDER BY rowid",
        )
        .bind(&run_id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(RunStatus {
            run_id,
            state,
            phase,
            connections,
        }))
    }

    pub(crate) async fn set_phase(&self, run: &str, phase: &str) -> Result<()> {
        sqlx::query("UPDATE sync_runs SET phase = ? WHERE id = ?")
            .bind(phase)
            .bind(run)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn set_read_result(
        &self,
        run: &str,
        connection: &str,
        status: &str,
        error: Option<&Error>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE sync_run_connections SET read_status = ?, error_json = ?
             WHERE run_id = ? AND connection_id = ?",
        )
        .bind(status)
        .bind(error.map(|error| error.response().to_string()))
        .bind(run)
        .bind(connection)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    #[cfg(feature = "anytype")]
    pub(crate) async fn read_succeeded(&self, run: &str, connection: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT read_status = 'succeeded' FROM sync_run_connections WHERE run_id = ? AND connection_id = ?"
        ).bind(run).bind(connection).fetch_one(&self.pool).await?)
    }

    pub(crate) async fn set_write_result(
        &self,
        run: &str,
        connection: &str,
        status: &str,
        error: Option<&Error>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE sync_run_connections SET write_status = ?, error_json = COALESCE(?, error_json)
             WHERE run_id = ? AND connection_id = ?",
        )
        .bind(status)
        .bind(error.map(|error| error.response().to_string()))
        .bind(run)
        .bind(connection)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn interrupt_run(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "UPDATE sync_run_connections SET
                 read_status = CASE WHEN read_status IN ('running', 'pending') THEN 'interrupted' ELSE read_status END,
                 write_status = CASE WHEN write_status IN ('running', 'pending') THEN 'interrupted' ELSE write_status END,
                 error_json = COALESCE(error_json, ?)
             WHERE run_id = ? AND (read_status IN ('running', 'pending') OR write_status IN ('running', 'pending'))",
        ).bind(Error::Cancelled.response().to_string()).bind(id).execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE sync_runs SET state = 'interrupted', phase = 'finished', finished_at = ? WHERE id = ?",
        ).bind(timestamp()).bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn finish_run(&self, run: &str) -> Result<RunStatus> {
        sqlx::query(
            "WITH directions(status) AS (
                 SELECT read_status FROM sync_run_connections WHERE run_id = ?1 AND read_status IS NOT NULL
                 UNION ALL
                 SELECT write_status FROM sync_run_connections WHERE run_id = ?1 AND write_status IS NOT NULL
             )
             UPDATE sync_runs SET phase = 'finished', finished_at = ?2,
                 state = CASE
                     WHEN NOT EXISTS(SELECT 1 FROM directions WHERE status <> 'succeeded') THEN 'succeeded'
                     WHEN EXISTS(SELECT 1 FROM directions WHERE status IN ('succeeded', 'partial')) THEN 'partial'
                     ELSE 'failed'
                 END
             WHERE id = ?1",
        ).bind(run).bind(timestamp()).execute(&self.pool).await?;
        self.load_run(Some(run))
            .await?
            .ok_or(Error::Invalid("Запуск синхронизации не найден"))
    }
}

async fn recover_run(tx: &mut Transaction<'_, Sqlite>) -> Result<()> {
    sqlx::query(
        "UPDATE delivery_operations SET state = 'unknown', updated_at = ?
         WHERE state = 'in_flight' AND (? OR plan_id NOT IN (
             SELECT p.id FROM delivery_plans p JOIN connections c ON c.id = p.connection_id
             WHERE c.provider_key = 'anytype'
         ))",
    )
    .bind(timestamp())
    .bind(cfg!(feature = "anytype"))
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE sync_run_connections SET
             read_status = CASE WHEN read_status IN ('running', 'pending') THEN 'interrupted' ELSE read_status END,
             write_status = CASE WHEN write_status IN ('running', 'pending') THEN 'interrupted' ELSE write_status END,
             error_json = json_object('code', 'process_interrupted', 'message', 'Процесс синхронизации завершился')
         WHERE run_id IN (SELECT id FROM sync_runs WHERE state = 'running')
           AND (read_status IN ('running', 'pending') OR write_status IN ('running', 'pending'))"
    ).execute(&mut **tx).await?;
    sqlx::query(
        "UPDATE sync_runs SET state = 'interrupted', phase = 'finished', finished_at = ? WHERE state = 'running'"
    ).bind(timestamp()).execute(&mut **tx).await?;
    Ok(())
}
