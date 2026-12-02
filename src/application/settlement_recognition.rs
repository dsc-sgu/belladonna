use super::{Application, PostingDraft, SettlementDraft, SettlementOutcome, SettlementPreview};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementRecognitionPart {
    pub part_index: usize,
    pub account_id: String,
    pub amount_minor: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementRecognitionDraft {
    pub book_id: String,
    pub classifications: Vec<SettlementRecognitionPart>,
}

#[derive(Serialize)]
pub struct SettlementBookPreview {
    #[serde(flatten)]
    pub settlement: SettlementPreview,
    pub accounting_date: String,
    pub postings: Vec<PostingDraft>,
    pub closed_period_ids: Vec<String>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SettlementBookOutcome {
    #[serde(flatten)]
    pub settlement: SettlementOutcome,
    pub transaction_ids: Vec<String>,
    pub recognition_key: String,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ConfirmedSettlementPart {
    pub id: String,
    pub obligation_id: String,
    pub amount_minor: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmedSettlementRecognitionDraft {
    pub command_id: String,
    pub payment_revision: i64,
    pub allocation_ids: Vec<String>,
    pub recognition: SettlementRecognitionDraft,
}

#[derive(Serialize)]
pub struct RecognitionPreview {
    pub accounting_date: String,
    pub postings: Vec<PostingDraft>,
    pub closed_period_ids: Vec<String>,
}

impl Application {
    /// Lists active repayment parts for an existing payment.
    ///
    /// # Errors
    /// Returns an error when the payment is unknown or storage cannot be read.
    pub async fn list_confirmed_settlement_parts(
        &self,
        payment: &str,
    ) -> Result<Vec<ConfirmedSettlementPart>> {
        self.store.confirmed_settlement_parts(payment).await
    }

    /// Previews recognition of previously confirmed repayment parts.
    ///
    /// # Errors
    /// Returns an error for stale versions, unavailable parts, or an invalid classification.
    pub async fn preview_recognition(
        &self,
        payment: &str,
        draft: &ConfirmedSettlementRecognitionDraft,
    ) -> Result<RecognitionPreview> {
        draft.validate()?;
        self.store.preview_recognition(payment, draft).await
    }

    /// Recognizes previously confirmed parts without applying repayment again.
    ///
    /// # Errors
    /// Returns an error for stale drafts, duplicate recognition, or a closed period.
    pub async fn apply_recognition(
        &self,
        payment: &str,
        draft: &ConfirmedSettlementRecognitionDraft,
    ) -> Result<String> {
        draft.validate()?;
        self.store.apply_recognition(payment, draft).await
    }

    /// Projects repayment balances and accounting recognition in the selected book.
    ///
    /// # Errors
    /// Returns an error when the economic or accounting draft is invalid.
    pub async fn preview_settlement_with_recognition(
        &self,
        payment: &str,
        draft: &SettlementDraft,
        recognition: &SettlementRecognitionDraft,
    ) -> Result<SettlementBookPreview> {
        draft.validate()?;
        recognition.check_amounts(draft.parts.iter().map(|part| part.amount_minor))?;
        self.store
            .preview_settlement_with_recognition(payment, draft, recognition)
            .await
    }

    /// Records repayment allocations and their postings in one transaction.
    ///
    /// # Errors
    /// Returns an error when either draft is invalid, an accounting period is closed or storage fails.
    pub async fn confirm_settlement_with_recognition(
        &self,
        payment: &str,
        draft: &SettlementDraft,
        recognition: &SettlementRecognitionDraft,
    ) -> Result<SettlementBookOutcome> {
        draft.validate()?;
        recognition.check_amounts(draft.parts.iter().map(|part| part.amount_minor))?;
        self.store
            .confirm_settlement_with_recognition(payment, draft, recognition)
            .await
    }
}

impl ConfirmedSettlementRecognitionDraft {
    fn validate(&self) -> Result<()> {
        let unique: std::collections::HashSet<_> = self.allocation_ids.iter().collect();
        if self.command_id.trim().is_empty()
            || unique.is_empty()
            || unique.len() != self.allocation_ids.len()
        {
            return Err(Error::Invalid(
                "Укажите идентификатор команды и разные части погашения",
            ));
        }
        Ok(())
    }
}

impl SettlementRecognitionDraft {
    pub(crate) fn check_amounts(&self, amounts: impl ExactSizeIterator<Item = i64>) -> Result<()> {
        let mut classified = vec![0_i64; amounts.len()];
        for part in &self.classifications {
            let amount = classified
                .get_mut(part.part_index)
                .ok_or(Error::Invalid("Часть погашения не найдена"))?;
            if part.amount_minor <= 0 {
                return Err(Error::Invalid("Сумма назначения должна быть положительной"));
            }
            *amount = amount
                .checked_add(part.amount_minor)
                .ok_or(Error::Invalid("Переполнение суммы назначения"))?;
        }
        if amounts
            .zip(classified)
            .any(|(amount, total)| amount != total)
        {
            return Err(Error::Invalid(
                "Назначения должны покрывать каждую часть погашения",
            ));
        }
        Ok(())
    }
}
