use super::Application;
use super::sync::SelectedConnection;
use crate::{Error, Result};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

pub struct WriteContext {
    pub connection_id: String,
    pub scope: String,
    pub config_revision: i64,
    pub operation_key: String,
}

pub enum WriteAttempt {
    Confirmed(Value),
    Rejected,
    Unknown,
    RejectedWithDiagnostic(Value),
    UnknownWithDiagnostic(Value),
}

pub enum Reconciliation {
    Confirmed(Value),
    Retry,
    Unknown,
}

#[async_trait::async_trait]
pub trait WriteDriver: Send + Sync {
    /// Projects local data into an ordered plan without performing external writes.
    fn prepare(&self, current: &Value) -> Vec<Value> {
        vec![current.clone()]
    }

    /// Finalizes an operation using acknowledgements of its predecessors.
    fn resolve(&self, operation: &Value, _previous: &[Value]) -> Value {
        operation.clone()
    }

    /// Bounds network writes. Synchronous file replacement waits for the underlying operation.
    fn write_timeout(&self) -> Option<Duration> {
        Some(WRITE_TIMEOUT)
    }

    /// Sends the finalized request. A rejection certifies the request had no effect.
    async fn write(&self, context: &WriteContext, request: &Value) -> WriteAttempt;

    /// A retry must be safe with the same scope, request and operation key.
    async fn reconcile(&self, _context: &WriteContext, _request: &Value) -> Reconciliation {
        Reconciliation::Unknown
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct Plan {
    pub(crate) id: String,
    pub(crate) destination_scope: String,
    pub(crate) config_revision: i64,
    pub(crate) from_change_seq: Option<i64>,
    pub(crate) through_change_seq: Option<i64>,
    pub(crate) batch_kind: String,
}

#[derive(sqlx::FromRow)]
pub(crate) struct Operation {
    pub(crate) key: String,
    pub(crate) state: String,
    pub(crate) payload_json: sqlx::types::Json<Value>,
    pub(crate) request_json: Option<sqlx::types::Json<Value>>,
    pub(crate) ack_json: Option<sqlx::types::Json<Value>>,
    pub(crate) retry_authorized: bool,
}

pub(crate) struct Incomplete {
    pub(crate) completed: bool,
    pub(crate) error: Error,
}

impl From<Error> for Incomplete {
    fn from(error: Error) -> Self {
        Self {
            completed: false,
            error,
        }
    }
}

impl Application {
    /// Returns the unconfirmed operation blocking the pending plan for an Anytype connection.
    ///
    /// # Errors
    /// Returns an error if the local plan cannot be read.
    #[cfg(feature = "anytype")]
    pub async fn anytype_delivery_details(&self, connection: &str) -> Result<Value> {
        self.store.anytype_delivery_details(connection).await
    }

    /// Authorizes one retry of a specific unconfirmed Anytype creation.
    ///
    /// # Errors
    /// Returns an error if synchronization is active, the operation changed, or storage fails.
    #[cfg(feature = "anytype")]
    pub async fn authorize_anytype_create_retry(&self, key: &str) -> Result<()> {
        let _lock = self.acquire_sync_lock().await?;
        self.store.authorize_anytype_create_retry(key).await
    }

    pub(crate) async fn write_destination(
        &self,
        connection: &SelectedConnection,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), Incomplete> {
        #[cfg(feature = "anytype")]
        if connection.provider_key == "anytype" {
            return self.write_anytype(connection, cancel).await;
        }
        if connection.provider_key != "json" {
            return Err(Error::Invalid("Провайдер записи недоступен").into());
        }
        if let Some(scope) = &connection.external_scope_id {
            self.json_output_path(std::path::Path::new(scope)).await?;
        }
        let writer = self.json_writer.as_ref();
        self.resume_delivery(connection, writer, cancel).await?;
        if !cancel.is_cancelled() {
            self.send_next_plan(connection, writer, cancel).await?;
        }
        Ok(())
    }

    #[cfg(feature = "anytype")]
    async fn write_anytype(
        &self,
        connection: &SelectedConnection,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), Incomplete> {
        let mut writer = self.anytype_writer(connection).await?;
        self.resume_delivery(connection, &writer, cancel).await?;
        if cancel.is_cancelled() {
            return Ok(());
        }
        let exports_ledger = writer.exports_ledger();
        writer.refresh_mappings().await?;
        let missing = if exports_ledger {
            writer.missing_ledger_mappings()
        } else {
            Vec::new()
        };
        self.send_next_plan(connection, &writer, cancel).await?;
        if missing.is_empty() {
            Ok(())
        } else {
            Err(Incomplete {
                completed: true,
                error: Error::IncompleteLedgerMapping(missing),
            })
        }
    }

    async fn resume_delivery(
        &self,
        connection: &SelectedConnection,
        writer: &dyn WriteDriver,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), Incomplete> {
        self.store.supersede_rejected_plan(connection).await?;
        if let Some(plan) = self.store.pending_plan(&connection.id).await? {
            self.send_plan(connection, &plan, writer, cancel).await?;
        }
        Ok(())
    }

    async fn send_next_plan(
        &self,
        connection: &SelectedConnection,
        writer: &dyn WriteDriver,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), Incomplete> {
        if let Some(plan) = self.store.prepare_plan(connection, writer).await? {
            self.send_plan(connection, &plan, writer, cancel).await?;
        }
        Ok(())
    }

    async fn send_plan(
        &self,
        connection: &SelectedConnection,
        plan: &Plan,
        writer: &dyn WriteDriver,
        cancel: &CancellationToken,
    ) -> std::result::Result<(), Incomplete> {
        if connection.external_scope_id.as_deref() != Some(&plan.destination_scope) {
            return Err(Error::DeliveryUnknown.into());
        }
        let operations = self.store.operations(&plan.id).await?;
        let mut acknowledgements = Vec::new();
        for operation in operations {
            if let Some(ack) = operation.ack_json {
                acknowledgements.push(ack.0);
                continue;
            }
            if cancel.is_cancelled() {
                return Err(Error::Cancelled.into());
            }
            let context = WriteContext {
                connection_id: connection.id.clone(),
                scope: plan.destination_scope.clone(),
                config_revision: plan.config_revision,
                operation_key: operation.key.clone(),
            };
            let request = operation.request_json.as_ref().map_or_else(
                || writer.resolve(&operation.payload_json.0, &acknowledgements),
                |request| request.0.clone(),
            );
            match self
                .send_operation(writer, &context, &request, &operation, cancel)
                .await
            {
                Ok(ack) => acknowledgements.push(ack),
                Err(error) => {
                    return Err(Incomplete {
                        completed: !acknowledgements.is_empty(),
                        error,
                    });
                }
            }
        }
        self.store.complete_plan(connection, plan).await?;
        Ok(())
    }

    async fn send_operation(
        &self,
        writer: &dyn WriteDriver,
        context: &WriteContext,
        request: &Value,
        operation: &Operation,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        let key = &context.operation_key;
        let uncertain = matches!(operation.state.as_str(), "unknown" | "in_flight");
        if uncertain && !operation.retry_authorized {
            match tokio::time::timeout(WRITE_TIMEOUT, writer.reconcile(context, request))
                .await
                .unwrap_or(Reconciliation::Unknown)
            {
                Reconciliation::Confirmed(ack) => {
                    self.store
                        .confirm_operation(&context.connection_id, key, &ack)
                        .await?;
                    return Ok(ack);
                }
                Reconciliation::Unknown => return Err(Error::DeliveryUnknown),
                Reconciliation::Retry => {}
            }
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        self.store.mark_in_flight(key, request).await?;
        if cancel.is_cancelled() {
            self.store
                .mark_unconfirmed(key, if uncertain { "unknown" } else { "failed" }, None)
                .await?;
            return Err(Error::Cancelled);
        }
        let attempt = if let Some(timeout) = writer.write_timeout() {
            tokio::time::timeout(timeout, writer.write(context, request))
                .await
                .unwrap_or_else(|_| {
                    WriteAttempt::UnknownWithDiagnostic(json!({
                        "reason": "Истекло время ожидания отправки"
                    }))
                })
        } else {
            writer.write(context, request).await
        };
        match attempt {
            WriteAttempt::Confirmed(ack) => {
                self.store
                    .confirm_operation(&context.connection_id, key, &ack)
                    .await?;
                Ok(ack)
            }
            failure => self.record_delivery_failure(key, failure).await,
        }
    }

    async fn record_delivery_failure(&self, key: &str, failure: WriteAttempt) -> Result<Value> {
        let (error, state, diagnostic) = match failure {
            WriteAttempt::Rejected => (Error::DeliveryRejected, "failed", None),
            WriteAttempt::Unknown => (Error::DeliveryUnknown, "unknown", None),
            WriteAttempt::RejectedWithDiagnostic(diagnostic) => {
                (Error::DeliveryRejected, "failed", Some(diagnostic))
            }
            WriteAttempt::UnknownWithDiagnostic(diagnostic) => {
                (Error::DeliveryUnknown, "unknown", Some(diagnostic))
            }
            WriteAttempt::Confirmed(ack) => return Ok(ack),
        };
        self.store
            .mark_unconfirmed(key, state, diagnostic.as_ref())
            .await?;
        if let Some(diagnostic) = diagnostic {
            eprintln!(
                "Отправка {key}: {error}. {}",
                json!({
                    "method": diagnostic["method"], "endpoint": diagnostic["endpoint"],
                    "status": diagnostic["status"], "reason": diagnostic["reason"],
                })
            );
        }
        Err(error)
    }
}
