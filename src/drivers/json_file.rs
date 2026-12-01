use crate::{Error, Result};
use serde::Serialize;
use std::io::Write;
use std::path::PathBuf;

pub(crate) async fn publish(
    path: PathBuf,
    snapshot: impl Serialize + Send + 'static,
) -> Result<()> {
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
