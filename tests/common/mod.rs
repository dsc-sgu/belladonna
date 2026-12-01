use belladonna::application::SecretStore;
use belladonna::{Error, Result};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Default)]
pub struct MemorySecrets(Mutex<BTreeMap<String, String>>);

#[async_trait::async_trait]
impl SecretStore for MemorySecrets {
    async fn put(&self, value: &str) -> Result<String> {
        let reference = uuid::Uuid::new_v4().to_string();
        self.0
            .lock()
            .unwrap()
            .insert(reference.clone(), value.into());
        Ok(reference)
    }

    async fn get(&self, reference: &str) -> Result<String> {
        self.find(reference).await?.ok_or(Error::SecretUnavailable)
    }

    async fn find(&self, reference: &str) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(reference).cloned())
    }

    async fn remove(&self, reference: &str) -> Result<()> {
        self.0.lock().unwrap().remove(reference);
        Ok(())
    }
}
