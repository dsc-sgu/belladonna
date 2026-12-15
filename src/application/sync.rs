use super::Application;
use crate::{Error, Result};
use serde::Serialize;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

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

pub(crate) struct ActiveRun {
    id: String,
    cancel: CancellationToken,
    updates: watch::Receiver<RunStatus>,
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

    /// Runs a synchronization and waits for the saved result.
    ///
    /// # Errors
    /// Returns an error if no run can be started or its state cannot be saved.
    pub async fn sync_run(&self) -> Result<RunStatus> {
        let id = self.start_sync().await?;
        self.wait_for_sync(&id).await
    }

    /// Starts a run in the current process and returns its ID after saving its selection.
    ///
    /// # Errors
    /// Returns an error when the directory is busy, the selection is empty or storage fails.
    pub async fn start_sync(&self) -> Result<String> {
        let lock = self.acquire_sync_lock().await?;
        let (id, selected) = self.store.prepare_run().await?;
        let initial = self
            .store
            .load_run(Some(&id))
            .await?
            .ok_or(Error::RunAborted)?;
        let (updates, receiver) = watch::channel(initial);
        let cancel = CancellationToken::new();
        let mut active = self.active.lock().map_err(|_| Error::RunAborted)?;
        *active = Some(ActiveRun {
            id: id.clone(),
            cancel: cancel.clone(),
            updates: receiver,
        });
        drop(active);

        let app = self.clone();
        let run = id.clone();
        tokio::spawn(async move {
            let result = app.coordinate(&run, &selected, &cancel, &updates).await;
            if let Ok(mut active) = app.active.lock()
                && active.as_ref().is_some_and(|active| active.id == run)
            {
                *active = None;
            }
            drop(lock);
            if let Ok(status) = result {
                updates.send_replace(status);
            }
        });
        Ok(id)
    }

    /// Gets live snapshots for a run started by this application instance.
    #[must_use]
    pub fn subscribe_sync(&self, id: &str) -> Option<watch::Receiver<RunStatus>> {
        let active = self.active.lock().ok()?;
        active
            .as_ref()
            .filter(|active| active.id == id)
            .map(|active| active.updates.clone())
    }

    /// Requests cancellation at the next safe boundary.
    ///
    /// # Errors
    /// Returns an error if this application instance does not control the run.
    pub async fn cancel_sync(&self, id: &str) -> Result<()> {
        {
            let active = self.active.lock().map_err(|_| Error::RunAborted)?;
            if let Some(active) = active.as_ref().filter(|active| active.id == id) {
                active.cancel.cancel();
                return Ok(());
            }
        }
        if self
            .store
            .load_run(Some(id))
            .await?
            .is_some_and(|run| run.phase == "finished")
        {
            return Ok(());
        }
        Err(Error::NotRunOwner)
    }

    /// Waits for the saved final result of a run.
    ///
    /// # Errors
    /// Returns an error if the run is absent, belongs to another process or failed to save a result.
    pub async fn wait_for_sync(&self, id: &str) -> Result<RunStatus> {
        if let Some(mut updates) = self.subscribe_sync(id)
            && let Ok(status) = updates.wait_for(|status| status.phase == "finished").await
        {
            return Ok(status.clone());
        }
        let status = self
            .get_sync_status(Some(id))
            .await?
            .ok_or(Error::RunAborted)?;
        if status.phase == "finished" {
            return Ok(status);
        }
        Err(Error::RunAborted)
    }

    async fn coordinate(
        &self,
        id: &str,
        selected: &[SelectedConnection],
        cancel: &CancellationToken,
        updates: &watch::Sender<RunStatus>,
    ) -> Result<RunStatus> {
        for source in selected.iter().filter(|connection| connection.read_enabled) {
            if cancel.is_cancelled() {
                break;
            }
            self.store
                .set_read_result(id, &source.id, "running", None)
                .await?;
            self.publish_sync_status(id, updates).await?;
            let mut resolved_id = source.id.clone();
            let result = match source.provider_key.as_str() {
                #[cfg(feature = "anytype")]
                "anytype" => self.read_anytype(source, cancel).await,
                "ofx" => self.read_ofx(source, cancel).await,
                "fns" => self.read_fns(source, id, &mut resolved_id, cancel).await,
                _ => Err(super::fns::SourceFailure {
                    error: Error::Invalid("Провайдер чтения недоступен"),
                    applied: false,
                }),
            };
            let (status, error) = match &result {
                Ok(()) => ("succeeded", None),
                Err(failure) if matches!(failure.error, Error::Cancelled) => {
                    ("interrupted", Some(&failure.error))
                }
                Err(failure) if failure.applied => ("partial", Some(&failure.error)),
                Err(failure) => ("failed", Some(&failure.error)),
            };
            self.store
                .set_read_result(id, &resolved_id, status, error)
                .await?;
            self.publish_sync_status(id, updates).await?;
        }
        if !cancel.is_cancelled() {
            self.store.set_phase(id, "write").await?;
            self.write_selected(id, selected, cancel, updates).await?;
        }
        if cancel.is_cancelled() {
            self.store.interrupt_run(id).await?;
            return self
                .store
                .load_run(Some(id))
                .await?
                .ok_or(Error::RunAborted);
        }
        self.store.finish_run(id).await
    }

    async fn write_selected(
        &self,
        id: &str,
        selected: &[SelectedConnection],
        cancel: &CancellationToken,
        updates: &watch::Sender<RunStatus>,
    ) -> Result<()> {
        for destination in selected
            .iter()
            .filter(|connection| connection.write_enabled)
        {
            if cancel.is_cancelled() {
                break;
            }
            #[cfg(feature = "anytype")]
            if destination.read_enabled
                && destination.provider_key == "anytype"
                && !self.store.read_succeeded(id, &destination.id).await?
            {
                self.store
                    .set_write_result(id, &destination.id, "skipped", None)
                    .await?;
                self.publish_sync_status(id, updates).await?;
                continue;
            }
            self.store
                .set_write_result(id, &destination.id, "running", None)
                .await?;
            self.publish_sync_status(id, updates).await?;
            let result = self.write_destination(destination, cancel).await;
            let (status, error) = match &result {
                Ok(()) => ("succeeded", None),
                Err(failure) if matches!(failure.error, Error::Cancelled) => {
                    ("interrupted", Some(&failure.error))
                }
                Err(failure) if failure.completed => ("partial", Some(&failure.error)),
                Err(failure) => ("failed", Some(&failure.error)),
            };
            self.store
                .set_write_result(id, &destination.id, status, error)
                .await?;
            self.publish_sync_status(id, updates).await?;
        }
        Ok(())
    }

    async fn publish_sync_status(
        &self,
        id: &str,
        updates: &watch::Sender<RunStatus>,
    ) -> Result<()> {
        let status = self
            .store
            .load_run(Some(id))
            .await?
            .ok_or(Error::RunAborted)?;
        updates.send_replace(status);
        Ok(())
    }

    pub(super) async fn acquire_sync_lock(&self) -> Result<std::fs::File> {
        let path = self.directory.join("sync.lock");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match fs2::FileExt::try_lock_exclusive(&file) {
            Ok(()) => Ok(file),
            Err(error) if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
                let active = self.store.active_run_id().await?;
                Err(Error::SyncBusy(active))
            }
            Err(error) => Err(Error::Io(error)),
        }
    }
}
