use super::{Result, Store};
use chrono::{NaiveDate, Utc};
use fns::firefox::{FNS_ORIGIN, FirefoxAuthenticator};
use serde::Serialize;
use std::{io::Write, path::PathBuf};
use tokio_util::sync::CancellationToken;

#[derive(Serialize)]
pub struct FnsExport {
    pub file: Option<PathBuf>,
    pub downloaded: usize,
    pub unavailable: usize,
}

impl Store {
    /// Открывает форму входа ФНС и выгружает чеки в `raw/fns` без изменения снимка.
    ///
    /// # Errors
    /// Вход, чтение чеков или запись не удались, либо пользователь отменил выгрузку.
    pub async fn export_fns(
        &self,
        from: Option<NaiveDate>,
        cancel: &CancellationToken,
    ) -> Result<FnsExport> {
        self.init()?;
        let mut session = FirefoxAuthenticator::default()
            .sign_in(None, cancel)
            .await?;
        let client = fns::Client::new(FNS_ORIGIN)?;
        let download = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(fns::Error::Cancelled.into()),
            result = client.download(&mut session, from) => result?,
        };
        self.save_fns(&download)
    }

    fn save_fns(&self, download: &fns::Download) -> Result<FnsExport> {
        let file = if download.documents.is_empty() {
            None
        } else {
            let dir = self.root.join("raw/fns");
            let path = dir.join(format!(
                "fns-{}.json",
                Utc::now().format("%Y%m%dT%H%M%S%fZ")
            ));
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(&serde_json::to_vec(&download.documents)?)?;
            temp.as_file().sync_all()?;
            temp.persist_noclobber(&path).map_err(|e| e.error)?;
            Some(path)
        };
        Ok(FnsExport {
            file,
            downloaded: download.documents.len(),
            unavailable: download.unavailable,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Store;

    #[test]
    fn exports_can_be_imported_without_overwriting_previous_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        store.init().unwrap();
        let document = r#"{"fiscalDriveNumber":"001","fiscalDocumentNumber":5,"fiscalSign":"0009",
            "dateTime":"2026-03-01T00:00:00","operationType":1,"totalSum":100,
            "items":[{"sum":100,"quantity":1,"price":100}]}"#;
        let download = fns::Download {
            documents: vec![serde_json::from_str(document).unwrap()],
            unavailable: 0,
        };
        let first = store.save_fns(&download).unwrap().file.unwrap();
        let second = store.save_fns(&download).unwrap().file.unwrap();
        assert_ne!(first, second);
        assert!(first.is_file() && second.is_file());
        assert_eq!(store.rebuild().unwrap().total_receipts, 1);
    }
}
