use crate::application::SecretStore;
use crate::{Error, Result};

const SERVICE: &str = "belladona.anytype";

pub(crate) struct SystemSecrets;

#[async_trait::async_trait]
impl SecretStore for SystemSecrets {
    async fn put(&self, value: &str) -> Result<String> {
        let reference = uuid::Uuid::new_v4().to_string();
        let value = value.to_owned();
        tokio::task::spawn_blocking(move || {
            let entry = entry(&reference)?;
            entry
                .set_password(&value)
                .map_err(|_| Error::SecretUnavailable)?;
            Ok(reference)
        })
        .await?
    }

    async fn get(&self, reference: &str) -> Result<String> {
        let reference = reference.to_owned();
        tokio::task::spawn_blocking(move || {
            entry(&reference)?
                .get_password()
                .map_err(|_| Error::SecretUnavailable)
        })
        .await?
    }

    async fn remove(&self, reference: &str) -> Result<()> {
        let reference = reference.to_owned();
        tokio::task::spawn_blocking(move || match entry(&reference)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::SecretUnavailable),
        })
        .await?
    }
}

fn entry(reference: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, reference).map_err(|_| Error::SecretUnavailable)
}
