use super::{
    SqliteStore,
    ledger::{check_book, post_transaction},
    new_id, timestamp, upsert_source,
};
use crate::application::{BankEntryView, BankPostingSource, PostingDraft, PostingSide};
use crate::integrations::bank::ofx::{Entry, Statement};
use crate::{Error, Result};
use serde_json::{json, value::to_raw_value};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, SqliteConnection, Transaction};

impl SqliteStore {
    pub(crate) async fn insert_ofx_connection(
        &self,
        name: &str,
        path: &str,
        csv: Option<&str>,
    ) -> Result<String> {
        let id = new_id();
        sqlx::query(
            "INSERT INTO connections(id, provider_key, name, read_enabled, write_enabled, settings_json)
             VALUES (?, 'ofx', ?, 1, 0, ?)",
        ).bind(&id).bind(name).bind(json!({"ofx_path":path, "ofx_csv_path":csv}).to_string()).execute(&self.pool).await?;
        Ok(id)
    }

    pub(crate) async fn bank_entries(
        &self,
        connection: Option<&str>,
    ) -> Result<Vec<BankEntryView>> {
        Ok(sqlx::query_as(
            "SELECT e.id, e.bank_account_id, e.external_key, e.accounting_date, e.currency_code,
                    e.signed_amount_minor, e.counterparty_name, e.mcc, e.bank_category, c.bank_card_id, c.card_origin
             FROM bank_entries e LEFT JOIN bank_entry_card_links c ON c.bank_entry_id = e.id
             WHERE ?1 IS NULL OR EXISTS (
                 SELECT 1 FROM statement_entries se JOIN bank_statements s ON s.id = se.statement_id
                 WHERE se.entry_id = e.id AND s.connection_id = ?1
             )
             ORDER BY e.accounting_date, e.id",
        )
        .bind(connection)
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) async fn map_bank_account(
        &self,
        book: &str,
        bank_account: &str,
        ledger_account: &str,
    ) -> Result<()> {
        let result = sqlx::query(
            "INSERT INTO bank_account_mappings(book_id, bank_account_id, ledger_account_id, currency_code)
             SELECT l.book_id, b.id, l.id, l.currency_code FROM ledger_accounts l
             JOIN bank_accounts b ON b.id = ?
             WHERE l.book_id = ? AND l.id = ? AND l.account_type IN ('asset', 'liability')
               AND l.account_role IS NULL AND l.archived_at IS NULL
             ON CONFLICT(book_id, bank_account_id) DO UPDATE SET
                 ledger_account_id = excluded.ledger_account_id, currency_code = excluded.currency_code",
        )
        .bind(bank_account)
        .bind(book)
        .bind(ledger_account)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(Error::Invalid(
                "Для сопоставления нужен действующий денежный счёт книги",
            ));
        }
        Ok(())
    }

    pub(crate) async fn post_saved_bank_entries(
        &self,
        book: &str,
        entries: &[String],
    ) -> Result<Vec<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_book(&mut tx, book).await?;
        let mut ids = Vec::with_capacity(entries.len());
        for entry in entries {
            ids.push(post_bank_entry(&mut tx, book, entry).await?);
        }
        tx.commit().await?;
        Ok(ids)
    }

    pub(crate) async fn transaction_bank_sources(
        &self,
        book: &str,
        transaction: &str,
    ) -> Result<Vec<BankPostingSource>> {
        let mut tx = self.pool.begin().await?;
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ledger_transactions WHERE book_id = ? AND id = ?)",
        )
        .bind(book)
        .bind(transaction)
        .fetch_one(&mut *tx)
        .await?;
        if !found {
            return Err(Error::Invalid("Транзакция не найдена в книге"));
        }
        let sources = sqlx::query_as(
            "SELECT l.posting_id, l.reconciled_at, e.id, e.bank_account_id, e.external_key,
                    e.accounting_date, e.currency_code, e.signed_amount_minor, e.counterparty_name, e.mcc, e.bank_category, c.bank_card_id, c.card_origin,
                    d.manual_transaction_id AS original_manual_transaction_id,
                    r.refund_document_id, r.original_purchase_id
             FROM postings p
             JOIN bank_posting_links l ON l.posting_id = p.id
             JOIN bank_entries e ON e.id = l.bank_entry_id
             LEFT JOIN bank_entry_card_links c ON c.bank_entry_id = e.id
             LEFT JOIN bank_manual_match_decisions d ON d.corrected_transaction_id = p.transaction_id
             LEFT JOIN bank_refunds r ON r.transaction_id = ?2 AND r.book_id = l.book_id AND r.bank_entry_id = e.id
             WHERE p.book_id = ?1 AND (
                 p.transaction_id = ?2 OR l.bank_entry_id IN (
                     SELECT bank_entry_id FROM bank_allocations WHERE transaction_id = ?2
                     UNION ALL SELECT bank_entry_id FROM bank_refunds WHERE transaction_id = ?2
                     UNION ALL SELECT outgoing_entry_id FROM own_transfers WHERE outgoing_transaction_id = ?2
                     UNION ALL SELECT incoming_entry_id FROM own_transfers WHERE incoming_transaction_id = ?2
                     UNION ALL
                     SELECT s.bank_entry_id FROM settlement_recognition_parts r
                     JOIN postings recognized ON recognized.id = r.posting_id
                     JOIN settlement_allocations a ON a.id = r.settlement_allocation_id
                     JOIN bank_payment_sources s ON s.payment_id = a.payment_id
                     WHERE recognized.transaction_id = ?2
                     UNION ALL
                     SELECT s.bank_entry_id FROM advance_reserve_postings r
                     JOIN payment_advances a ON a.id = r.advance_id
                     JOIN bank_payment_sources s ON s.payment_id = a.payment_id
                     WHERE r.transaction_id = ?2
                     UNION ALL
                     SELECT s.bank_entry_id FROM advance_uses u
                     JOIN payment_advances a ON a.id = u.advance_id
                     JOIN bank_payment_sources s ON s.payment_id IN (a.payment_id, u.refund_payment_id)
                     WHERE u.transaction_id = ?2
                 )
             ) ORDER BY p.line_no",
        )
        .bind(book)
        .bind(transaction)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(sources)
    }

    pub(crate) async fn reconcile_bank_posting(
        &self,
        book: &str,
        posting: &str,
        entry: &str,
    ) -> Result<i64> {
        sqlx::query_scalar(
            "UPDATE bank_posting_links AS l SET reconciled_at = COALESCE(reconciled_at, ?)
             WHERE l.book_id = ? AND l.posting_id = ? AND l.bank_entry_id = ?
               AND EXISTS (
                 SELECT 1 FROM postings p
                 JOIN ledger_transactions t ON t.id = p.transaction_id
                 JOIN bank_entries e ON e.id = l.bank_entry_id
                 WHERE p.id = l.posting_id AND e.currency_code = p.currency_code
                   AND e.accounting_date = t.accounting_date
                   AND e.signed_amount_minor = CASE p.side WHEN 'debit' THEN p.amount_minor ELSE -p.amount_minor END
               )
             RETURNING reconciled_at",
        ).bind(timestamp()).bind(book).bind(posting).bind(entry)
            .fetch_optional(&self.pool).await?
            .ok_or(Error::Invalid("Строка выписки не соответствует денежной проводке"))
    }

    pub(crate) async fn save_ofx(
        &self,
        connection: &str,
        text: &str,
        batch: Vec<Statement>,
    ) -> Result<String> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
        let new_statement: Option<String> = sqlx::query_scalar(
            "INSERT INTO bank_statements(id, connection_id, file_hash, imported_at, posting_times_indexed)
             VALUES (?, ?, ?, ?, 1) ON CONFLICT(connection_id, file_hash) DO NOTHING RETURNING id",
        ).bind(new_id()).bind(connection).bind(&hash).bind(timestamp()).fetch_optional(&mut *tx).await?;
        let (statement, index_statement, is_new) = if let Some(id) = new_statement {
            (id, true, true)
        } else {
            let (id, indexed): (String, bool) = sqlx::query_as(
                "SELECT id, posting_times_indexed AND EXISTS (
                    SELECT 1 FROM bank_statement_sections WHERE statement_id = bank_statements.id
                 ) FROM bank_statements WHERE connection_id = ? AND file_hash = ?",
            )
            .bind(connection)
            .bind(hash)
            .fetch_one(&mut *tx)
            .await?;
            (id, !indexed, false)
        };
        if index_statement {
            for group in batch {
                let account = save_bank_account(&mut tx, &group.account_key).await?;
                save_statement_section(&mut tx, connection, &statement, &account, &group).await?;
                for entry in group.entries {
                    save_bank_entry(
                        &mut tx,
                        connection,
                        &statement,
                        &account,
                        &group.currency,
                        &entry,
                    )
                    .await?;
                }
            }
        }
        if is_new {
            super::bank_manual_matches::match_statement_payments(&mut tx, &statement).await?;
        } else if index_statement {
            sqlx::query("UPDATE bank_statements SET posting_times_indexed = 1 WHERE id = ?")
                .bind(&statement)
                .execute(&mut *tx)
                .await?;
        }
        if index_statement {
            register_statement_payments(&mut tx, &statement).await?;
        }
        tx.commit().await?;
        Ok(statement)
    }
}

async fn register_statement_payments(db: &mut SqliteConnection, statement: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO payments(id, paid_on, direction, currency_code, amount_minor)
         SELECT 'bank:' || e.id, e.accounting_date,
                CASE WHEN e.signed_amount_minor < 0 THEN 'outgoing' ELSE 'incoming' END,
                e.currency_code, ABS(e.signed_amount_minor)
         FROM statement_entries x JOIN bank_entries e ON e.id = x.entry_id
         WHERE x.statement_id = ?
           AND NOT EXISTS (SELECT 1 FROM bank_payment_sources s WHERE s.bank_entry_id = e.id)",
    )
    .bind(statement)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO bank_payment_sources(bank_entry_id, payment_id, currency_code)
         SELECT e.id, 'bank:' || e.id, e.currency_code
         FROM statement_entries x JOIN bank_entries e ON e.id = x.entry_id
         WHERE x.statement_id = ?
           AND NOT EXISTS (SELECT 1 FROM bank_payment_sources s WHERE s.bank_entry_id = e.id)",
    )
    .bind(statement)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn post_bank_entry(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
) -> Result<String> {
    let posted = sqlx::query_scalar(
        "SELECT p.transaction_id FROM bank_posting_links l JOIN postings p ON p.id = l.posting_id
         WHERE l.book_id = ? AND l.bank_entry_id = ?",
    )
    .bind(book)
    .bind(entry)
    .fetch_optional(&mut *db)
    .await?;
    if let Some(id) = posted {
        return Ok(id);
    }
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pending_bank_manual_matches WHERE book_id = ? AND bank_entry_id = ?
           AND manual_transaction_id NOT IN (SELECT transaction_id FROM changed_manual_transactions))",
    ).bind(book).bind(entry).fetch_one(&mut *db).await?;
    if pending {
        return Err(Error::Invalid(
            "Сначала согласуйте строку выписки с ручной оплатой",
        ));
    }
    let movement = bank_movement(db, book, entry).await?;
    let amount = movement
        .signed_amount_minor
        .checked_abs()
        .ok_or(Error::Invalid("Переполнение суммы выписки"))?;
    let bank_side = if movement.signed_amount_minor.is_positive() {
        PostingSide::Debit
    } else {
        PostingSide::Credit
    };
    let unallocated = clearing_account(db, book).await?;
    let id = post_transaction(
        db,
        book,
        &movement.accounting_date,
        "bank_movement",
        movement
            .counterparty_name
            .as_deref()
            .unwrap_or("Банковская операция"),
        &[
            PostingDraft {
                account_id: movement.ledger_account_id,
                side: bank_side,
                amount_minor: amount,
            },
            PostingDraft {
                account_id: unallocated,
                side: bank_side.opposite(),
                amount_minor: amount,
            },
        ],
    )
    .await?;
    link_bank_entry(db, book, entry, &movement.currency_code, &id).await?;
    Ok(id)
}

pub(super) async fn clearing_account(db: &mut SqliteConnection, book: &str) -> Result<String> {
    Ok(sqlx::query_scalar(
        "INSERT INTO ledger_accounts(id, book_id, name, account_type, account_role)
         VALUES (?, ?, 'Неразнесённые операции', 'asset', 'unallocated')
         ON CONFLICT(book_id, account_role) DO UPDATE SET account_role = excluded.account_role
         RETURNING id",
    )
    .bind(new_id())
    .bind(book)
    .fetch_one(db)
    .await?)
}

pub(super) async fn link_bank_entry(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
    currency: &str,
    transaction: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO bank_posting_links(book_id, bank_entry_id, posting_id, currency_code)
         SELECT ?, ?, id, ? FROM postings WHERE transaction_id = ? AND line_no = 0",
    )
    .bind(book)
    .bind(entry)
    .bind(currency)
    .bind(transaction)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn bank_movement(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
) -> Result<BankMovement> {
    sqlx::query_as(
        "SELECT m.ledger_account_id, e.accounting_date, e.currency_code, e.signed_amount_minor,
                e.counterparty_name
         FROM bank_entries e JOIN bank_account_mappings m
           ON m.bank_account_id = e.bank_account_id AND m.currency_code = e.currency_code
         WHERE e.id = ? AND m.book_id = ?",
    )
    .bind(entry)
    .bind(book)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Invalid(
        "Строка выписки не найдена или её счёт и валюта не сопоставлены",
    ))
}

#[derive(sqlx::FromRow)]
pub(super) struct BankMovement {
    pub(super) ledger_account_id: String,
    pub(super) accounting_date: String,
    currency_code: String,
    pub(super) signed_amount_minor: i64,
    counterparty_name: Option<String>,
}

async fn save_bank_account(tx: &mut Transaction<'_, Sqlite>, key: &str) -> Result<String> {
    Ok(sqlx::query_scalar(
        "INSERT INTO bank_accounts(id, provider_key, external_account_key)
         VALUES (?, 'ofx', ?) ON CONFLICT(provider_key, external_account_key)
         DO UPDATE SET external_account_key = excluded.external_account_key RETURNING id",
    )
    .bind(new_id())
    .bind(key)
    .fetch_one(&mut **tx)
    .await?)
}

async fn save_statement_section(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    statement: &str,
    account: &str,
    group: &Statement,
) -> Result<()> {
    let section: i64 = sqlx::query_scalar(
        "INSERT INTO bank_statement_sections(statement_id, bank_account_id, account_type,
                                             currency_code, starts_at, ends_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(statement)
    .bind(account)
    .bind(&group.account_type)
    .bind(&group.currency)
    .bind(&group.start)
    .bind(&group.end)
    .fetch_one(&mut **tx)
    .await?;
    for bonus in &group.bonuses {
        let key = serde_json::to_string(&(account, &bonus.fitid))?;
        let source = upsert_source(
            tx,
            connection,
            "bank_bonus",
            &key,
            &to_raw_value(&bonus.raw)?,
        )
        .await?;
        sqlx::query(
            "INSERT INTO bank_statement_bonuses(section_id, source_record_id)
             VALUES (?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(section)
        .bind(source)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn save_bank_entry(
    tx: &mut Transaction<'_, Sqlite>,
    connection: &str,
    statement: &str,
    account: &str,
    currency: &str,
    entry: &Entry,
) -> Result<()> {
    let id: String = sqlx::query_scalar(
        "INSERT INTO bank_entries(id, bank_account_id, external_key, accounting_date,
                                   currency_code, signed_amount_minor, counterparty_name, bank_category)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(bank_account_id, external_key) DO UPDATE SET
             counterparty_name = COALESCE(bank_entries.counterparty_name, excluded.counterparty_name),
             bank_category = COALESCE(bank_entries.bank_category, excluded.bank_category)
         WHERE bank_entries.accounting_date = excluded.accounting_date
           AND bank_entries.currency_code = excluded.currency_code
           AND bank_entries.signed_amount_minor = excluded.signed_amount_minor
         RETURNING id",
    ).bind(new_id()).bind(account).bind(&entry.external_key).bind(&entry.accounting_date)
        .bind(currency).bind(entry.amount_minor).bind(&entry.counterparty).bind(&entry.category)
        .fetch_optional(&mut **tx).await?
        .ok_or(Error::Invalid("Сумма или дата строки OFX с тем же FITID изменилась"))?;
    let source_key = serde_json::to_string(&(account, &entry.external_key))?;
    let source = upsert_source(
        tx,
        connection,
        "bank_entry",
        &source_key,
        &to_raw_value(&entry.raw)?,
    )
    .await?;
    sqlx::query(
        "INSERT INTO statement_entries(statement_id, entry_id, source_record_id, posted_at_local) VALUES (?, ?, ?, ?)
         ON CONFLICT(statement_id, entry_id) DO UPDATE SET posted_at_local = excluded.posted_at_local",
    )
    .bind(statement)
    .bind(id)
    .bind(source)
    .bind(&entry.posted_at_local)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(super) struct PostedBankEntry {
    pub(super) accounting_date: String,
    pub(super) currency_code: String,
    pub(super) signed_amount_minor: i64,
    pub(super) clearing_account_id: String,
    pub(super) ledger_account_id: String,
}

pub(super) async fn posted_bank_entry(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
) -> Result<PostedBankEntry> {
    sqlx::query_as(
        "SELECT e.accounting_date, e.currency_code, e.signed_amount_minor,
                a.id AS clearing_account_id, p.account_id AS ledger_account_id
         FROM bank_posting_links l
         JOIN bank_entries e ON e.id = l.bank_entry_id
         JOIN postings p ON p.id = l.posting_id
         JOIN ledger_transactions t ON t.id = p.transaction_id
         JOIN bank_payment_sources s ON s.bank_entry_id = e.id
         JOIN ledger_accounts a ON a.book_id = l.book_id AND a.account_role = 'unallocated'
         WHERE l.book_id = ? AND e.id = ?
           AND (t.transaction_kind = 'bank_movement'
                OR EXISTS (SELECT 1 FROM manual_payment_postings m
                           WHERE m.payment_id = s.payment_id AND m.transaction_id = t.id))",
    )
    .bind(book)
    .bind(entry)
    .fetch_optional(db)
    .await?
    .ok_or(Error::Invalid(
        "Строка выписки не проведена через счёт неразнесённых операций",
    ))
}

pub(super) async fn other_bank_entry_uses(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
    use_kind: &str,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(SUM(u.amount_minor), 0)
         FROM bank_payment_sources s JOIN payment_amount_uses u ON u.payment_id = s.payment_id
         WHERE s.bank_entry_id = ? AND (u.book_id IS NOT ? OR u.use_kind <> ?)",
    )
    .bind(entry)
    .bind(book)
    .bind(use_kind)
    .fetch_one(db)
    .await?)
}

pub(super) async fn revise_bank_payment(db: &mut SqliteConnection, entry: &str) -> Result<()> {
    sqlx::query(
        "UPDATE payments SET revision = revision + 1
         WHERE id = (SELECT payment_id FROM bank_payment_sources WHERE bank_entry_id = ?)",
    )
    .bind(entry)
    .execute(db)
    .await?;
    Ok(())
}
