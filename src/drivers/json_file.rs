use crate::application::{Reconciliation, WriteAttempt, WriteContext, WriteDriver};
use crate::{Error, Result};
use serde::Serialize;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;

async fn publish(path: PathBuf, snapshot: impl Serialize + Send + 'static) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let directory = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .ok_or(Error::Invalid("Укажите файл выгрузки"))?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(temporary.as_file_mut(), &snapshot)?;
        temporary.write_all(b"\n")?;
        temporary.as_file().sync_all()?;
        temporary.persist(path).map_err(|error| error.error)?;
        Ok(())
    })
    .await?
}

pub(crate) struct JsonFile;

#[async_trait::async_trait]
impl WriteDriver for JsonFile {
    async fn write(&self, context: &WriteContext, request: &Value) -> WriteAttempt {
        match publish((&context.scope).into(), request.clone()).await {
            Ok(()) => WriteAttempt::Confirmed(Value::Null),
            Err(Error::Task(_)) => WriteAttempt::Unknown,
            Err(_) => WriteAttempt::Rejected,
        }
    }

    async fn reconcile(&self, _: &WriteContext, _: &Value) -> Reconciliation {
        Reconciliation::Retry
    }
}
