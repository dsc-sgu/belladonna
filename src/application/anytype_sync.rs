use super::sync::SelectedConnection;
use super::{AnytypeMapping, Application};
use crate::drivers::anytype::{AnytypeClient, writer::AnytypeWriter};
use crate::{Error, Result};
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct Settings {
    pub(crate) base_url: String,
    pub(crate) space_id: String,
    pub(crate) mappings: Vec<AnytypeMapping>,
}

impl Application {
    pub(crate) async fn anytype_writer(
        &self,
        connection: &SelectedConnection,
    ) -> Result<AnytypeWriter> {
        let settings: Settings = serde_json::from_value(connection.settings_json.0.clone())?;
        let reference = connection
            .credential_ref
            .as_ref()
            .ok_or(Error::SecretUnavailable)?;
        Ok(AnytypeWriter {
            client: AnytypeClient::new(&settings.base_url, self.secrets.get(reference).await?)?,
            space: settings.space_id,
            mappings: settings.mappings,
        })
    }
}
