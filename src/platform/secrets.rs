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
        self.find(reference).await?.ok_or(Error::SecretUnavailable)
    }

    async fn find(&self, reference: &str) -> Result<Option<String>> {
        let reference = reference.to_owned();
        tokio::task::spawn_blocking(move || match entry(&reference)?.get_password() {
            Ok(password) => Ok(Some(password)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::SecretUnavailable),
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
