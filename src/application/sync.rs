use super::Application;
use crate::drivers::json_file;
use crate::{Error, Result};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct RunStatus {
    pub run_id: String,
    pub state: String,
    pub phase: String,
    pub connections: Vec<ConnectionResult>,
}

#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
pub struct ConnectionResult {
    pub connection_id: String,
    pub read_status: Option<String>,
    pub write_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<sqlx::types::Json<serde_json::Value>>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct SelectedConnection {
    pub(crate) id: String,
    pub(crate) provider_key: String,
    pub(crate) external_scope_id: Option<String>,
    pub(crate) read_enabled: bool,
    pub(crate) write_enabled: bool,
    pub(crate) config_revision: i64,
    pub(crate) settings_json: sqlx::types::Json<serde_json::Value>,
    pub(crate) credential_ref: Option<String>,
}

impl Application {
    /// Returns the saved state of a run or the latest run when no ID is given.
    ///
    /// # Errors
    /// Returns an error if an explicit ID is absent or storage cannot be read.
    pub async fn get_sync_status(&self, id: Option<&str>) -> Result<Option<RunStatus>> {
        let status = self.store.load_run(id).await?;
        if id.is_some() && status.is_none() {
            return Err(Error::Invalid("Запуск синхронизации не найден"));
        }
        Ok(status)
    }

    /// Runs a synchronization using the saved selection.
    ///
    /// # Errors
    /// Returns an error if no run can be started or its state cannot be saved.
    pub async fn sync_run(&self) -> Result<RunStatus> {
        let (id, selected) = self.store.prepare_run().await?;
        for source in selected.iter().filter(|connection| connection.read_enabled) {
            let error = Error::Invalid("Для архивного подключения используйте import fns-archive");
            self.store.set_read_result(&id, &source.id, &error).await?;
        }
        self.store.set_phase(&id, "write").await?;
        for destination in selected
            .iter()
            .filter(|connection| connection.write_enabled)
        {
            self.store
                .set_write_result(&id, &destination.id, "running", None)
                .await?;
            let result = self.write_destination(destination).await;
            let (status, error) = match &result {
                Ok(()) => ("succeeded", None),
                Err(error) => ("failed", Some(error)),
            };
            self.store
                .set_write_result(&id, &destination.id, status, error)
                .await?;
        }
        self.store.finish_run(&id).await
    }

    async fn write_destination(&self, connection: &SelectedConnection) -> Result<()> {
        let path = connection
            .external_scope_id
            .as_ref()
            .ok_or(Error::Invalid("Для назначения требуется путь выгрузки"))?;
        if let Some((snapshot, through)) =
            self.store.snapshot_for_destination(&connection.id).await?
        {
            json_file::publish(path.into(), snapshot).await?;
            self.store.confirm_snapshot(&connection.id, through).await?;
        }
        Ok(())
    }
}
