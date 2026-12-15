use super::sync::SelectedConnection;
use super::{AnytypeMapping, Application};
use crate::integrations::anytype::{AnytypeClient, writer::AnytypeWriter};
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

impl Application {
    pub(crate) async fn read_anytype(
        &self,
        source: &SelectedConnection,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> std::result::Result<(), super::fns::SourceFailure> {
        let mut applied = false;
        self.read_anytype_objects(source, cancel, &mut applied)
            .await
            .map_err(|error| super::fns::SourceFailure { error, applied })
    }

    async fn read_anytype_objects(
        &self,
        source: &SelectedConnection,
        cancel: &tokio_util::sync::CancellationToken,
        applied: &mut bool,
    ) -> Result<()> {
        let mut writer = self.anytype_writer(source).await?;
        writer.refresh_mappings().await?;
        for kind in [
            "store",
            "counterparty",
            "expense_category",
            "receipt",
            "expense",
            "ledger_transaction",
        ] {
            let Some(rule) = writer.mappings.iter().find(|rule| rule.local_type == kind) else {
                continue;
            };
            let ledger_description = kind == "ledger_transaction";
            if ledger_description && !rule.fields.iter().any(|field| field.direction.imports()) {
                continue;
            }
            let fields: Vec<&str> = rule
                .fields
                .iter()
                .filter(|field| ledger_description || field.direction.imports())
                .map(|field| field.external_field.as_str())
                .collect();
            let mut offset = 0usize;
            let mut seen = std::collections::HashSet::new();
            loop {
                let page = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(Error::Cancelled),
                    page = writer.client.search_page(&writer.space, &rule.external_type, &fields, offset) => page?,
                };
                let parsed = page
                    .data
                    .iter()
                    .map(|raw| {
                        let object: crate::integrations::anytype::reader::RemoteObject =
                            serde_json::from_str(raw.get())?;
                        if object.kind != rule.external_type
                            || object.id.is_empty()
                            || object
                                .space_id
                                .as_ref()
                                .is_some_and(|id| id != &writer.space)
                            || !seen.insert(object.id.clone())
                        {
                            return Err(Error::Invalid(
                                "Anytype вернул объект вне запрошенной порции",
                            ));
                        }
                        Ok((object, raw.as_ref()))
                    })
                    .collect::<Result<Vec<_>>>()?;
                if !parsed.is_empty() {
                    if ledger_description {
                        let outcome = self
                            .store
                            .import_ledger_descriptions(&source.id, rule, &parsed)
                            .await?;
                        *applied = true;
                        outcome?;
                    } else {
                        self.store
                            .import_anytype_page(&source.id, rule, &parsed)
                            .await?;
                        *applied = true;
                    }
                }
                if !page.has_more {
                    break;
                }
                offset = offset
                    .checked_add(parsed.len())
                    .ok_or(Error::Invalid("Превышен размер истории Anytype"))?;
            }
            if ledger_description {
                continue;
            }
            self.read_anytype_deletions(
                source,
                &writer,
                &rule.external_type,
                &seen,
                cancel,
                applied,
            )
            .await?;
        }
        Ok(())
    }

    async fn read_anytype_deletions(
        &self,
        source: &SelectedConnection,
        writer: &AnytypeWriter,
        external_type: &str,
        seen: &std::collections::HashSet<String>,
        cancel: &tokio_util::sync::CancellationToken,
        applied: &mut bool,
    ) -> Result<()> {
        for external_id in self
            .store
            .anytype_external_ids(&source.id, external_type)
            .await?
        {
            if seen.contains(&external_id) {
                continue;
            }
            let deleted = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Error::Cancelled),
                deleted = writer.client.explicitly_deleted(&writer.space, &external_id) => deleted?,
            };
            if deleted {
                self.store
                    .apply_anytype_deletion(&source.id, external_type, &external_id)
                    .await?;
                *applied = true;
            }
        }
        Ok(())
    }
}

impl Application {
    /// Assigns the only connection allowed to import an editable field.
    ///
    /// # Errors
    /// Returns an error when the entity or the eligible mapped connection is unavailable.
    pub async fn assign_field_owner(
        &self,
        entity: &str,
        field: &str,
        connection: &str,
    ) -> Result<()> {
        if field == "description" {
            return self
                .store
                .assign_transaction_description_owner(entity, connection)
                .await;
        }
        self.store
            .assign_field_owner(entity, field, connection)
            .await
    }

    /// Lists the Anytype connections eligible to import the given expense field.
    ///
    /// # Errors
    /// Returns an error when storage cannot be read.
    pub async fn eligible_field_owners(
        &self,
        entity: &str,
        field: &str,
    ) -> Result<Vec<super::ConnectionView>> {
        self.store.eligible_field_owners(entity, field).await
    }
}
