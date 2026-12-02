use super::{required, required_revision};
use belladonna::application::{Application, PurchaseIdentityDraft};
use belladonna::{Error, Result};
use serde_json::{Value, json};

pub(super) async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    let purchase = required(input, "purchase")?;
    match action {
        "economy_purchase_review" => {
            let (purchase, candidates, counterparties) = tokio::try_join!(
                app.get_purchase(purchase),
                app.get_purchase_identity_candidates(purchase),
                app.get_counterparties(),
            )?;
            Ok(
                json!({"purchase":purchase, "candidates":candidates, "counterparties":counterparties}),
            )
        }
        "economy_purchase_annotate" => {
            let revision = required_revision(input, "revision")?;
            let labels: Vec<String> = required(input, "labels")?
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
            app.set_purchase_annotations(purchase, revision, &labels)
                .await?;
            Ok(json!({"id":purchase}))
        }
        "economy_purchase_merge" => {
            let draft = PurchaseIdentityDraft {
                command_id: uuid::Uuid::new_v4().to_string(),
                alias_id: required(input, "alias")?.to_owned(),
                canonical_revision: required_revision(input, "revision")?,
                alias_revision: required_revision(input, "alias_revision")?,
            };
            let id = app.confirm_purchase_identity(purchase, &draft).await?;
            Ok(json!({"id":id}))
        }
        "economy_purchase_archive" => {
            app.archive_purchase(purchase, required_revision(input, "revision")?)
                .await?;
            Ok(json!({"id":purchase, "archived":true}))
        }
        "economy_purchase_shop" => {
            app.link_receipt_shop_counterparty(
                required(input, "receipt")?,
                required(input, "counterparty")?,
            )
            .await?;
            Ok(json!({"id":purchase}))
        }
        _ => Err(Error::Invalid("Неизвестная операция покупки")),
    }
}
