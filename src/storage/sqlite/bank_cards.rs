use super::{SqliteStore, new_id};
use crate::application::{BankCardDraft, BankCardView};
use crate::{Error, Result};

impl SqliteStore {
    pub(crate) async fn create_bank_card(
        &self,
        account: &str,
        draft: BankCardDraft,
    ) -> Result<BankCardView> {
        sqlx::query_as(
            "INSERT INTO bank_cards(id, bank_account_id, display_name, last_four, expires_in_month, status)
             SELECT ?, id, ?, ?, ?, 'active' FROM bank_accounts WHERE id = ?
             RETURNING id, bank_account_id, display_name, last_four, expires_in_month, status, replaces_card_id",
        ).bind(new_id()).bind(draft.display_name).bind(draft.last_four).bind(draft.expires_in_month)
            .bind(account).fetch_optional(&self.pool).await?
            .ok_or(Error::Invalid("Банковский счёт не найден"))
    }

    pub(crate) async fn bank_cards(&self, account: &str) -> Result<Vec<BankCardView>> {
        Ok(sqlx::query_as(
            "SELECT id, bank_account_id, display_name, last_four, expires_in_month, status, replaces_card_id
             FROM bank_cards WHERE bank_account_id = ? ORDER BY display_name, id",
        ).bind(account).fetch_all(&self.pool).await?)
    }

    pub(crate) async fn update_bank_card(
        &self,
        card: &str,
        draft: BankCardDraft,
    ) -> Result<BankCardView> {
        sqlx::query_as(
            "UPDATE bank_cards SET display_name = ?, last_four = ?, expires_in_month = ? WHERE id = ?
             RETURNING id, bank_account_id, display_name, last_four, expires_in_month, status, replaces_card_id",
        ).bind(draft.display_name).bind(draft.last_four).bind(draft.expires_in_month)
            .bind(card).fetch_optional(&self.pool).await?
            .ok_or(Error::Invalid("Банковская карта не найдена"))
    }

    pub(crate) async fn replace_bank_card(
        &self,
        card: &str,
        draft: BankCardDraft,
    ) -> Result<BankCardView> {
        sqlx::query_as(
            "INSERT INTO bank_cards(id, bank_account_id, display_name, last_four, expires_in_month, status, replaces_card_id)
             SELECT ?, bank_account_id, ?, ?, ?, 'active', id FROM bank_cards WHERE id = ?
             ON CONFLICT(replaces_card_id) DO UPDATE SET replaces_card_id = excluded.replaces_card_id
             WHERE bank_cards.display_name IS excluded.display_name AND bank_cards.last_four IS excluded.last_four
               AND bank_cards.expires_in_month IS excluded.expires_in_month
             RETURNING id, bank_account_id, display_name, last_four, expires_in_month, status, replaces_card_id",
        ).bind(new_id()).bind(draft.display_name).bind(draft.last_four).bind(draft.expires_in_month)
            .bind(card).fetch_optional(&self.pool).await?
            .ok_or(Error::Invalid("Карта не найдена или её перевыпуск уже зарегистрирован"))
    }

    pub(crate) async fn close_bank_card(&self, card: &str) -> Result<()> {
        let changed = sqlx::query("UPDATE bank_cards SET status = 'closed' WHERE id = ?")
            .bind(card)
            .execute(&self.pool)
            .await?;
        if changed.rows_affected() != 1 {
            return Err(Error::Invalid("Банковская карта не найдена"));
        }
        Ok(())
    }

    pub(crate) async fn assign_bank_entry_card(&self, entry: &str, card: &str) -> Result<()> {
        let changed = sqlx::query(
            "INSERT INTO bank_entry_card_links(bank_entry_id, bank_account_id, bank_card_id, card_origin)
             SELECT e.id, e.bank_account_id, c.id, 'manual' FROM bank_entries e
             JOIN bank_cards c ON c.bank_account_id = e.bank_account_id
             WHERE e.id = ? AND c.id = ?
             ON CONFLICT(bank_entry_id) DO UPDATE SET bank_card_id = excluded.bank_card_id, card_origin = 'manual'",
        ).bind(entry).bind(card).execute(&self.pool).await?;
        if changed.rows_affected() != 1 {
            return Err(Error::Invalid(
                "Карта и операция должны принадлежать одному банковскому счёту",
            ));
        }
        Ok(())
    }
}
