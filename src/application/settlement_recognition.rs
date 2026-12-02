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

impl Application {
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
        check_classifications(draft, recognition)?;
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
        check_classifications(draft, recognition)?;
        self.store
            .confirm_settlement_with_recognition(payment, draft, recognition)
            .await
    }
}

fn check_classifications(
    draft: &SettlementDraft,
    recognition: &SettlementRecognitionDraft,
) -> Result<()> {
    let mut classified = vec![0_i64; draft.parts.len()];
    for part in &recognition.classifications {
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
    if draft
        .parts
        .iter()
        .zip(classified)
        .any(|(part, total)| part.amount_minor != total)
    {
        return Err(Error::Invalid(
            "Назначения должны покрывать каждую часть погашения",
        ));
    }
    Ok(())
}
