use crate::application::{Reconciliation, WriteAttempt, WriteContext, WriteDriver};
use serde_json::Value;
use std::io::Write;
use std::path::Path;

fn snapshot_bytes(request: &Value) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = serde_json::to_vec(request)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn publish(path: &Path, snapshot: &[u8]) -> WriteAttempt {
    let Some(directory) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) else {
        return WriteAttempt::Rejected;
    };
    let prepared = tempfile::NamedTempFile::new_in(directory).and_then(|mut temporary| {
        temporary.write_all(snapshot)?;
        temporary.as_file().sync_all()?;
        Ok(temporary)
    });
    let Ok(prepared) = prepared else {
        return WriteAttempt::Rejected;
    };
    if prepared.persist(path).is_err() {
        return WriteAttempt::Rejected;
    }
    confirm_published(directory)
}

fn confirm_published(directory: &Path) -> WriteAttempt {
    if cfg!(unix)
        && std::fs::File::open(directory)
            .and_then(|file| file.sync_all())
            .is_err()
    {
        return WriteAttempt::Unknown;
    }
    WriteAttempt::Confirmed(Value::Null)
}

pub(crate) struct JsonFile;

#[async_trait::async_trait]
impl WriteDriver for JsonFile {
    fn write_timeout(&self) -> Option<std::time::Duration> {
        None
    }

    async fn write(&self, context: &WriteContext, request: &Value) -> WriteAttempt {
        let path = context.scope.clone();
        let Ok(bytes) = snapshot_bytes(request) else {
            return WriteAttempt::Rejected;
        };
        tokio::task::spawn_blocking(move || publish(Path::new(&path), &bytes))
            .await
            .unwrap_or(WriteAttempt::Unknown)
    }

    async fn reconcile(&self, context: &WriteContext, request: &Value) -> Reconciliation {
        let (Ok(expected), Some(directory)) =
            (snapshot_bytes(request), Path::new(&context.scope).parent())
        else {
            return Reconciliation::Unknown;
        };
        if let Ok(actual) = tokio::fs::read(&context.scope).await
            && actual == expected
        {
            let directory = directory.to_owned();
            let confirmed =
                tokio::task::spawn_blocking(move || confirm_published(&directory)).await;
            return match confirmed {
                Ok(WriteAttempt::Confirmed(ack)) => Reconciliation::Confirmed(ack),
                _ => Reconciliation::Unknown,
            };
        }
        // Replacing a complete file with the same bytes is safe even if the previous publish succeeded.
        Reconciliation::Retry
    }
}
