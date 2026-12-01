use super::{Application, ledger::check_date};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum BankCardOrigin {
    Bank,
    Manual,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum BankCardStatus {
    Unknown,
    Active,
    Closed,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BankCardDraft {
    pub display_name: Option<String>,
    pub last_four: Option<String>,
    pub expires_in_month: Option<String>,
}

impl BankCardDraft {
    fn validate(mut self) -> Result<Self> {
        self.display_name = self.display_name.map(|name| name.trim().to_owned());
        if self.display_name.as_ref().is_some_and(String::is_empty) {
            return Err(Error::Invalid("Название карты не может быть пустым"));
        }
        if self
            .last_four
            .as_ref()
            .is_some_and(|last| last.len() != 4 || !last.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err(Error::Invalid("Укажите последние четыре цифры карты"));
        }
        if let Some(month) = &self.expires_in_month {
            check_date(&format!("{month}-01"))
                .map_err(|_| Error::Invalid("Укажите срок карты в формате ГГГГ-ММ"))?;
        }
        Ok(self)
    }
}

#[derive(Debug, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct BankCardView {
    pub id: String,
    pub bank_account_id: String,
    pub display_name: Option<String>,
    pub last_four: Option<String>,
    pub expires_in_month: Option<String>,
    pub status: BankCardStatus,
    pub replaces_card_id: Option<String>,
}

impl Application {
    /// Registers a card manually for the selected bank account.
    ///
    /// # Errors
    /// Returns an error for an invalid draft, unknown account or failed write.
    pub async fn create_bank_card(
        &self,
        account: &str,
        draft: BankCardDraft,
    ) -> Result<BankCardView> {
        self.store
            .create_bank_card(account, draft.validate()?)
            .await
    }

    /// Lists current and historical cards of the selected bank account.
    ///
    /// # Errors
    /// Returns an error if storage cannot be read.
    pub async fn list_bank_cards(&self, account: &str) -> Result<Vec<BankCardView>> {
        self.store.bank_cards(account).await
    }

    /// Updates display details or renews the same card.
    ///
    /// # Errors
    /// Returns an error for an invalid draft, unknown card or failed write.
    pub async fn update_bank_card(&self, card: &str, draft: BankCardDraft) -> Result<BankCardView> {
        self.store.update_bank_card(card, draft.validate()?).await
    }

    /// Records a replacement card for the same bank account.
    ///
    /// # Errors
    /// Returns an error for an invalid draft, unknown card, competing replacement or failed write.
    pub async fn replace_bank_card(
        &self,
        card: &str,
        draft: BankCardDraft,
    ) -> Result<BankCardView> {
        self.store.replace_bank_card(card, draft.validate()?).await
    }

    /// Records the confirmed closure of a card.
    ///
    /// # Errors
    /// Returns an error for an unknown card or failed write.
    pub async fn close_bank_card(&self, card: &str) -> Result<()> {
        self.store.close_bank_card(card).await
    }

    /// Assigns a card of the same bank account to the saved statement entry.
    ///
    /// # Errors
    /// Returns an error for missing records, different accounts or failed write.
    pub async fn assign_bank_entry_card(&self, entry: &str, card: &str) -> Result<()> {
        self.store.assign_bank_entry_card(entry, card).await
    }
}
