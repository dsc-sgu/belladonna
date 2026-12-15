use super::AnytypeClient;
use crate::application::{
    AnytypeFieldMapping, AnytypeMapping, FieldDirection, Reconciliation, WriteAttempt,
    WriteContext, WriteDriver, connections::is_ledger_anytype_type,
};
use ::anytype::WriteError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

pub(crate) struct AnytypeWriter {
    pub(crate) client: AnytypeClient,
    pub(crate) space: String,
    pub(crate) mappings: Vec<AnytypeMapping>,
}

#[derive(Deserialize, Serialize)]
struct ObjectOperation {
    entity: String,
    external_type: String,
    external_id: Option<String>,
    fields: Map<String, Value>,
    #[serde(default)]
    links: BTreeMap<String, String>,
    #[serde(default)]
    archive: bool,
}

const LEDGER_SECTIONS: [(&str, &str, &[&str]); 3] = [
    ("ledger_account", "ledger_accounts", &["name"]),
    (
        "ledger_transaction",
        "ledger_transactions",
        &["accounting_date"],
    ),
    (
        "posting",
        "postings",
        &["account_id", "transaction_id", "side", "amount_minor"],
    ),
];

impl AnytypeWriter {
    pub(crate) fn exports_ledger(&self) -> bool {
        self.mappings
            .iter()
            .any(|mapping| is_ledger_anytype_type(&mapping.local_type))
    }

    pub(crate) fn missing_ledger_mappings(&self) -> Vec<String> {
        let mut missing = Vec::new();
        for (kind, _, required) in LEDGER_SECTIONS {
            let Some(mapping) = self.mappings.iter().find(|rule| rule.local_type == kind) else {
                missing.push(kind.to_owned());
                continue;
            };
            for local_field in required {
                if !mapping.fields.iter().any(|field| {
                    field.local_field == *local_field
                        && matches!(
                            field.direction,
                            FieldDirection::Both | FieldDirection::Export
                        )
                }) {
                    missing.push(format!("{kind}.{local_field}"));
                }
            }
        }
        missing
    }

    pub(crate) async fn refresh_mappings(&mut self) -> crate::Result<()> {
        let mut active = Vec::new();
        for mut mapping in std::mem::take(&mut self.mappings) {
            let fields = match self
                .client
                .fields(&self.space, &mapping.external_type)
                .await
            {
                Ok(fields) => fields,
                Err(::anytype::Error::Status(404 | 410)) => continue,
                Err(error) => return Err(error.into()),
            };
            mapping.fields.retain(|rule| {
                fields.iter().any(|field| {
                    field.key == rule.external_field
                        && (mapping.local_type != "posting"
                            || !matches!(
                                rule.local_field.as_str(),
                                "account_id" | "transaction_id"
                            )
                            || field.format == "objects")
                })
            });
            active.push(mapping);
        }
        self.mappings = active;
        Ok(())
    }

    fn plan(&self, current: &Value) -> Vec<Value> {
        let bindings: Vec<Binding> =
            serde_json::from_value(current["bindings"].clone()).unwrap_or_default();
        let mut operations = Vec::new();
        let affected = current["affected"].as_array();
        let mut planned = HashMap::new();
        let legacy = [
            ("store", "stores"),
            ("counterparty", "counterparties"),
            ("expense_category", "categories"),
            ("receipt", "receipts"),
            ("expense", "expenses"),
        ];
        let ledger = LEDGER_SECTIONS
            .into_iter()
            .filter(|_| affected.is_none() && self.missing_ledger_mappings().is_empty())
            .map(|(kind, section, _)| (kind, section));
        for (kind, section) in legacy.into_iter().chain(ledger) {
            let Some(mapping) = self.mappings.iter().find(|rule| rule.local_type == kind) else {
                continue;
            };
            let Some(rows) = current[section].as_array() else {
                continue;
            };
            for row in rows {
                let Some(id) = row["id"].as_str() else {
                    continue;
                };
                if affected.is_some_and(|ids| !ids.iter().any(|entry| entry == id)) {
                    continue;
                }
                let bound = bindings.iter().find(|binding| {
                    binding.entity_id == id && binding.external_type == mapping.external_type
                });
                if bound.is_some_and(|b| b.state != "active") {
                    continue;
                }
                if let Some(operation) =
                    prepare_object(row, id, mapping, bound, &bindings, &planned)
                {
                    planned.insert(id, mapping.external_type.as_str());
                    operations.push(operation);
                }
            }
        }
        if let Some(archived) = current["archived_expenses"].as_array() {
            operations.extend(
                bindings
                    .iter()
                    .filter(|binding| {
                        binding.state == "active"
                            && archived.iter().any(|id| id == &binding.entity_id)
                            && self.mappings.iter().any(|mapping| {
                                mapping.local_type == "expense"
                                    && mapping.external_type == binding.external_type
                                    && mapping.fields.iter().any(|field| {
                                        matches!(
                                            field.direction,
                                            FieldDirection::Both | FieldDirection::Export
                                        )
                                    })
                            })
                    })
                    .map(|binding| {
                        json!({
                            "entity":binding.entity_id, "external_type":binding.external_type,
                            "external_id":binding.external_id, "fields":{}, "archive":true,
                        })
                    }),
            );
        }
        operations
    }
}

#[derive(Deserialize)]
struct Binding {
    entity_id: String,
    external_type: String,
    external_id: String,
    state: String,
    fields: Option<Value>,
}

fn prepare_object(
    row: &Value,
    id: &str,
    mapping: &AnytypeMapping,
    current: Option<&Binding>,
    bindings: &[Binding],
    planned: &HashMap<&str, &str>,
) -> Option<Value> {
    let mut operation = ObjectOperation {
        entity: id.to_owned(),
        external_type: mapping.external_type.clone(),
        external_id: current.map(|binding| binding.external_id.clone()),
        fields: Map::new(),
        links: BTreeMap::new(),
        archive: false,
    };
    for field in mapping.fields.iter().filter(|field| {
        matches!(
            field.direction,
            FieldDirection::Export | FieldDirection::Both
        )
    }) {
        let Some(value) = row.get(&field.local_field) else {
            continue;
        };
        if let Some(local) = linked_entity(&field.local_field, value) {
            if let Some(binding) = bindings
                .iter()
                .find(|binding| binding.entity_id == local && binding.state == "active")
            {
                operation
                    .fields
                    .insert(field.external_field.clone(), json!([binding.external_id]));
            } else if planned.contains_key(local) {
                operation
                    .links
                    .insert(field.external_field.clone(), local.to_owned());
            }
        } else {
            operation
                .fields
                .insert(field.external_field.clone(), outgoing_value(field, value));
        }
    }
    if let Some(previous) = current.and_then(|binding| binding.fields.as_ref()) {
        operation
            .fields
            .retain(|key, value| previous.get(key) != Some(value));
    }
    if operation.fields.is_empty() && operation.links.is_empty() {
        return None;
    }
    serde_json::to_value(operation).ok()
}

fn linked_entity<'a>(field: &str, value: &'a Value) -> Option<&'a str> {
    matches!(
        field,
        "receipt_id"
            | "store_id"
            | "counterparty_id"
            | "category_id"
            | "account_id"
            | "transaction_id"
    )
    .then(|| value.as_str())
    .flatten()
}

fn outgoing_value(field: &AnytypeFieldMapping, value: &Value) -> Value {
    if field.conversion.as_deref() == Some("rubles")
        && let Some(cents) = value.as_i64()
    {
        let amount = cents.unsigned_abs();
        let sign = if cents < 0 { "-" } else { "" };
        let decimal = format!("{sign}{}.{:02}", amount / 100, amount % 100);
        return serde_json::from_str(&decimal).unwrap_or_else(|_| value.clone());
    }
    value.clone()
}

fn acknowledgement(operation: &ObjectOperation, external_id: &str) -> Value {
    json!({"binding": {
        "entity_id": operation.entity, "external_type": operation.external_type,
        "external_id": external_id, "fields": operation.fields, "archived": operation.archive,
    }})
}

#[async_trait::async_trait]
impl WriteDriver for AnytypeWriter {
    fn prepare(&self, current: &Value) -> Vec<Value> {
        self.plan(current)
    }

    fn resolve(&self, operation: &Value, previous: &[Value]) -> Value {
        let mut result = operation.clone();
        let mut fields = result["fields"].as_object().cloned().unwrap_or_default();
        if let Some(links) = operation["links"].as_object() {
            for (field, link) in links {
                let bound = previous
                    .iter()
                    .map(|ack| &ack["binding"])
                    .find(|binding| binding["entity_id"] == *link);
                if let Some(id) = bound.and_then(|binding| binding["external_id"].as_str()) {
                    fields.insert(field.clone(), json!([id]));
                }
            }
        }
        result["fields"] = Value::Object(fields);
        result
    }

    async fn write(&self, _: &WriteContext, request: &Value) -> WriteAttempt {
        let Ok(operation) = serde_json::from_value::<ObjectOperation>(request.clone()) else {
            return WriteAttempt::Rejected;
        };
        if !operation.archive && operation.fields.is_empty() {
            return WriteAttempt::Confirmed(Value::Null);
        }
        self.send(&operation).await
    }

    async fn reconcile(&self, _: &WriteContext, request: &Value) -> Reconciliation {
        let Ok(operation) = serde_json::from_value::<ObjectOperation>(request.clone()) else {
            return Reconciliation::Unknown;
        };
        let Some(id) = operation.external_id.as_deref() else {
            return Reconciliation::Unknown;
        };
        if operation.archive {
            return if matches!(
                self.client.explicitly_deleted(&self.space, id).await,
                Ok(true)
            ) {
                Reconciliation::Confirmed(acknowledgement(&operation, id))
            } else {
                Reconciliation::Unknown
            };
        }
        let Ok(object) = self.client.object(&self.space, id).await else {
            return Reconciliation::Unknown;
        };
        if operation
            .fields
            .iter()
            .all(|(key, value)| &object["properties"][key] == value)
        {
            return Reconciliation::Confirmed(acknowledgement(&operation, id));
        }
        Reconciliation::Unknown
    }
}

impl AnytypeWriter {
    async fn send(&self, operation: &ObjectOperation) -> WriteAttempt {
        let result = match (operation.external_id.as_deref(), operation.archive) {
            (None, true) => return WriteAttempt::Rejected,
            (Some(id), true) => self
                .client
                .archive_object(&self.space, id)
                .await
                .map(|()| acknowledgement(operation, id)),
            (Some(id), false) => self
                .client
                .update_object(&self.space, id, &operation.fields)
                .await
                .map(|()| acknowledgement(operation, id)),
            (None, false) => self
                .client
                .create_object(&self.space, &operation.external_type, &operation.fields)
                .await
                .map(|id| acknowledgement(operation, &id)),
        };
        match result {
            Ok(ack) => WriteAttempt::Confirmed(ack),
            Err(WriteError::Rejected(Some(details))) => {
                WriteAttempt::RejectedWithDiagnostic(details)
            }
            Err(WriteError::Unknown(Some(details))) => WriteAttempt::UnknownWithDiagnostic(details),
            Err(WriteError::Rejected(None)) => WriteAttempt::Rejected,
            Err(WriteError::Unknown(None)) => WriteAttempt::Unknown,
        }
    }
}
