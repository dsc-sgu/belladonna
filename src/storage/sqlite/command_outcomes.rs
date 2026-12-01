use super::timestamp;
use crate::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;

pub(super) struct CommandOutcome<'a> {
    id: &'a str,
    kind: &'static str,
    hash: String,
}

impl<'a> CommandOutcome<'a> {
    pub(super) fn new(id: &'a str, kind: &'static str, request: &impl Serialize) -> Result<Self> {
        let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(request)?));
        Ok(Self { id, kind, hash })
    }

    pub(super) async fn read<T: DeserializeOwned>(
        &self,
        db: &mut SqliteConnection,
    ) -> Result<Option<T>> {
        let Some((kind, hash, json)) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT command_kind, request_hash, result_json FROM command_outcomes WHERE command_id = ?",
        ).bind(self.id).fetch_optional(db).await? else {
            return Ok(None);
        };
        if kind != self.kind || hash != self.hash {
            return Err(Error::CommandIdConflict);
        }
        Ok(Some(serde_json::from_str(&json)?))
    }

    pub(super) async fn save(
        &self,
        db: &mut SqliteConnection,
        result: &impl Serialize,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO command_outcomes(command_id, command_kind, request_hash, result_json, committed_at)
             VALUES (?, ?, ?, ?, ?)",
        ).bind(self.id).bind(self.kind).bind(&self.hash).bind(serde_json::to_string(result)?)
            .bind(timestamp()).execute(db).await?;
        Ok(())
    }
}
