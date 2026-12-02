use super::ledger_cli::{read, value};
use belladonna::Result;
use belladonna::application::{Application, BankManualDecision, BankPaymentReviewDraft};
use clap::Subcommand;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ReviewInput {
    Versioned(BankPaymentReviewDraft),
    Legacy(BankManualDecision),
}

#[derive(Subcommand)]
pub(super) enum PaymentTools {
    List,
    Show {
        #[arg(long)]
        id: String,
    },
    Funding {
        #[arg(long)]
        id: String,
        #[arg(long)]
        expected_revision: i64,
        #[arg(long)]
        input: PathBuf,
    },
    Post {
        #[arg(long)]
        id: String,
        #[arg(long)]
        book: String,
        #[arg(long)]
        input: PathBuf,
    },
    Settlements {
        #[arg(long)]
        id: String,
    },
    Recognize {
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        preview: bool,
    },
    Review {
        #[arg(long)]
        book: String,
        #[arg(long)]
        bank_entry: String,
    },
    Resolve {
        #[arg(long)]
        book: String,
        #[arg(long)]
        bank_entry: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
    },
    Advances {
        #[command(subcommand)]
        command: Advances,
    },
}

#[derive(Subcommand)]
pub(super) enum Advances {
    Show {
        #[arg(long)]
        id: String,
    },
    Reserve {
        #[arg(long)]
        payment: String,
        #[arg(long)]
        input: PathBuf,
    },
    Apply {
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
    },
    Refund {
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
    },
}

pub(super) async fn payments(app: &Application, command: PaymentTools) -> Result<Value> {
    match command {
        PaymentTools::List => value(app.get_payments().await?),
        PaymentTools::Show { id } => {
            let (payment, funding) =
                tokio::try_join!(app.get_payment(&id), app.get_payment_funding(&id))?;
            Ok(json!({"payment":payment, "funding":funding}))
        }
        PaymentTools::Funding {
            id,
            expected_revision,
            input,
        } => {
            let revision = app
                .set_payment_funding(&id, expected_revision, &read(&input).await?)
                .await?;
            Ok(json!({"id":id, "revision":revision}))
        }
        PaymentTools::Post { id, book, input } => Ok(
            json!({"transaction_id":app.post_manual_payment(&book, &id, &read(&input).await?).await?}),
        ),
        PaymentTools::Settlements { id } => value(app.list_confirmed_settlement_parts(&id).await?),
        PaymentTools::Recognize { id, input, preview } => {
            let draft = read(&input).await?;
            if preview {
                value(app.preview_recognition(&id, &draft).await?)
            } else {
                Ok(json!({"transaction_id":app.apply_recognition(&id, &draft).await?}))
            }
        }
        PaymentTools::Review { book, bank_entry } => {
            value(app.list_bank_manual_matches(&book, &bank_entry).await?)
        }
        PaymentTools::Resolve {
            book,
            bank_entry,
            id,
            input,
        } => {
            let corrected = match read(&input).await? {
                ReviewInput::Versioned(draft) => {
                    app.confirm_bank_payment_review(&book, &bank_entry, &id, &draft)
                        .await?
                }
                ReviewInput::Legacy(decision) => {
                    app.confirm_bank_manual_match(&book, &bank_entry, &id, decision)
                        .await?
                }
            };
            Ok(json!({"transaction_id": corrected}))
        }
        PaymentTools::Advances { command } => match command {
            Advances::Show { id } => value(app.get_advance(&id).await?),
            Advances::Reserve { payment, input } => {
                value(app.reserve_advance(&payment, &read(&input).await?).await?)
            }
            Advances::Apply { id, input } => {
                value(app.apply_advance(&id, &read(&input).await?).await?)
            }
            Advances::Refund { id, input } => {
                value(app.refund_advance(&id, &read(&input).await?).await?)
            }
        },
    }
}

#[derive(Subcommand)]
pub(super) enum PurchaseTools {
    Annotate {
        #[arg(long)]
        id: String,
        #[arg(long)]
        expected_revision: i64,
        #[arg(long)]
        input: PathBuf,
    },
    Candidates {
        #[arg(long)]
        id: String,
    },
    ConfirmIdentity {
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
    },
    Attributions {
        #[arg(long)]
        id: String,
    },
    Attribute {
        #[arg(long)]
        id: String,
        #[arg(long)]
        expected_revision: i64,
        #[arg(long)]
        input: PathBuf,
    },
}

pub(super) async fn purchases(app: &Application, command: PurchaseTools) -> Result<Value> {
    match command {
        PurchaseTools::Annotate {
            id,
            expected_revision,
            input,
        } => {
            let labels: Vec<String> = read(&input).await?;
            let revision = app
                .set_purchase_annotations(&id, expected_revision, &labels)
                .await?;
            Ok(json!({"id":id, "revision":revision}))
        }
        PurchaseTools::Candidates { id } => value(app.get_purchase_identity_candidates(&id).await?),
        PurchaseTools::ConfirmIdentity { id, input } => {
            let canonical = app
                .confirm_purchase_identity(&id, &read(&input).await?)
                .await?;
            Ok(json!({"id":canonical}))
        }
        PurchaseTools::Attributions { id } => value(app.get_purchase_attributions(&id).await?),
        PurchaseTools::Attribute {
            id,
            expected_revision,
            input,
        } => {
            let parts: Vec<_> = read(&input).await?;
            let revision = app
                .set_purchase_attributions(&id, expected_revision, &parts)
                .await?;
            Ok(json!({"id":id, "revision":revision}))
        }
    }
}
