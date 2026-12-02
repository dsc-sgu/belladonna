use super::{
    SqliteStore,
    bank::{
        PostedBankEntry, other_bank_entry_uses, post_bank_entry, posted_bank_entry,
        revise_bank_payment,
    },
    command_outcomes::CommandOutcome,
    ledger::post_transaction,
    new_id,
};
use crate::application::{OwnTransferDraft, OwnTransferView, PostingDraft, PostingSide};
use crate::{Error, Result};
use sqlx::SqliteConnection;

impl SqliteStore {
    pub(crate) async fn own_transfer(
        &self,
        book: &str,
        outgoing: &str,
    ) -> Result<Option<OwnTransferView>> {
        let mut db = self.pool.acquire().await?;
        read_transfer(&mut db, book, outgoing).await
    }

    pub(crate) async fn confirm_own_transfer(
        &self,
        book: &str,
        outgoing: &str,
        draft: &OwnTransferDraft,
    ) -> Result<OwnTransferView> {
        let command = CommandOutcome::new(
            &draft.command_id,
            "confirm_own_transfer",
            &(book, outgoing, draft),
        )?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(result) = command.read(&mut tx).await? {
            return Ok(result);
        }
        let result = apply_transfer(&mut tx, book, outgoing, draft).await?;
        command.save(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
}

async fn read_transfer(
    db: &mut SqliteConnection,
    book: &str,
    outgoing: &str,
) -> Result<Option<OwnTransferView>> {
    Ok(sqlx::query_as(
        "SELECT outgoing_transaction_id, incoming_transaction_id, transit_account_id,
                principal_minor, fee_account_id, fee_minor, incoming_entry_id
         FROM own_transfers WHERE book_id = ? AND outgoing_entry_id = ?",
    )
    .bind(book)
    .bind(outgoing)
    .fetch_optional(db)
    .await?)
}

async fn apply_transfer(
    db: &mut SqliteConnection,
    book: &str,
    outgoing: &str,
    draft: &OwnTransferDraft,
) -> Result<OwnTransferView> {
    let debit = ensure_movement(db, book, outgoing).await?;
    let existing = read_transfer(db, book, outgoing).await?;
    let mut transfer = if let Some(existing) = existing {
        check_transfer_terms(&existing, draft)?;
        existing
    } else {
        start_transfer(db, book, outgoing, draft, &debit).await?
    };
    if let Some(incoming) = draft
        .incoming_entry_id
        .as_deref()
        .filter(|_| transfer.incoming_entry_id.is_none())
    {
        let credit = ensure_movement(db, book, incoming).await?;
        let id = finish_transfer(db, book, outgoing, incoming, &debit, &credit, &transfer).await?;
        transfer.incoming_entry_id = Some(incoming.to_owned());
        transfer.incoming_transaction_id = Some(id);
    }
    Ok(transfer)
}

async fn ensure_movement(
    db: &mut SqliteConnection,
    book: &str,
    entry: &str,
) -> Result<PostedBankEntry> {
    post_bank_entry(db, book, entry).await?;
    posted_bank_entry(db, book, entry).await
}

fn check_transfer_terms(existing: &OwnTransferView, draft: &OwnTransferDraft) -> Result<()> {
    let fee = draft.fee.as_ref();
    if existing.principal_minor != draft.principal_minor
        || existing.fee_minor != fee.map_or(0, |fee| fee.amount_minor)
        || existing.fee_account_id.as_ref() != fee.map(|fee| &fee.account_id)
        || (draft.incoming_entry_id.is_some()
            && existing.incoming_entry_id.is_some()
            && draft.incoming_entry_id != existing.incoming_entry_id)
    {
        return Err(Error::Invalid(
            "Стороны или суммы отличаются от подтверждённого перевода",
        ));
    }
    Ok(())
}

async fn start_transfer(
    db: &mut SqliteConnection,
    book: &str,
    outgoing: &str,
    draft: &OwnTransferDraft,
    debit: &PostedBankEntry,
) -> Result<OwnTransferView> {
    let fee_minor = draft.fee.as_ref().map_or(0, |fee| fee.amount_minor);
    let total = draft
        .principal_minor
        .checked_add(fee_minor)
        .ok_or(Error::Invalid("Переполнение суммы перевода"))?;
    let consumed = other_bank_entry_uses(db, book, outgoing, "transfer").await?;
    if debit.signed_amount_minor >= 0 || total > -debit.signed_amount_minor - consumed {
        return Err(Error::Invalid(
            "Для перевода и комиссии недостаточно суммы списания",
        ));
    }
    let transit: String = sqlx::query_scalar(
        "INSERT INTO ledger_accounts(id, book_id, name, account_type, account_role)
         VALUES (?, ?, 'Деньги в пути', 'asset', 'money_in_transit')
         ON CONFLICT(book_id, account_role) DO UPDATE SET account_role = excluded.account_role RETURNING id",
    ).bind(new_id()).bind(book).fetch_one(&mut *db).await?;
    let mut postings = vec![
        posting(&transit, PostingSide::Debit, draft.principal_minor),
        posting(&debit.clearing_account_id, PostingSide::Credit, total),
    ];
    let fee_account_id = draft.fee.as_ref().map(|fee| &fee.account_id);
    if let Some(account) = fee_account_id {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ledger_accounts WHERE id = ? AND book_id = ? AND account_type = 'expense')",
        ).bind(account).bind(book).fetch_one(&mut *db).await?;
        if !valid {
            return Err(Error::Invalid("Для комиссии укажите расходный счёт книги"));
        }
        postings.push(posting(account, PostingSide::Debit, fee_minor));
    }
    let transaction = post_transaction(
        db,
        book,
        &debit.accounting_date,
        "manual",
        "Исходящая сторона перевода",
        &postings,
    )
    .await?;
    sqlx::query(
        "INSERT INTO own_transfers(book_id, outgoing_entry_id, currency_code, transit_account_id,
                                   principal_minor, fee_account_id, fee_minor, outgoing_transaction_id)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    ).bind(book).bind(outgoing).bind(&debit.currency_code).bind(&transit).bind(draft.principal_minor)
        .bind(fee_account_id).bind(fee_minor).bind(&transaction).execute(&mut *db).await?;
    revise_bank_payment(db, outgoing).await?;
    Ok(OwnTransferView {
        outgoing_transaction_id: transaction,
        incoming_transaction_id: None,
        transit_account_id: transit,
        principal_minor: draft.principal_minor,
        fee_account_id: fee_account_id.cloned(),
        fee_minor,
        incoming_entry_id: None,
    })
}

async fn finish_transfer(
    db: &mut SqliteConnection,
    book: &str,
    outgoing: &str,
    incoming: &str,
    debit: &PostedBankEntry,
    credit: &PostedBankEntry,
    transfer: &OwnTransferView,
) -> Result<String> {
    let consumed = other_bank_entry_uses(db, book, incoming, "none").await?;
    if credit.ledger_account_id == debit.ledger_account_id
        || credit.currency_code != debit.currency_code
        || credit.signed_amount_minor <= 0
        || transfer.principal_minor > credit.signed_amount_minor - consumed
    {
        return Err(Error::Invalid(
            "Зачисление должно покрывать перевод на другой счёт книги в той же валюте",
        ));
    }
    let postings = [
        posting(
            &credit.clearing_account_id,
            PostingSide::Debit,
            transfer.principal_minor,
        ),
        posting(
            &transfer.transit_account_id,
            PostingSide::Credit,
            transfer.principal_minor,
        ),
    ];
    let transaction = post_transaction(
        db,
        book,
        &credit.accounting_date,
        "manual",
        "Входящая сторона перевода",
        &postings,
    )
    .await?;
    sqlx::query(
        "UPDATE own_transfers SET incoming_entry_id = ?, incoming_transaction_id = ?
         WHERE book_id = ? AND outgoing_entry_id = ?",
    )
    .bind(incoming)
    .bind(&transaction)
    .bind(book)
    .bind(outgoing)
    .execute(&mut *db)
    .await?;
    revise_bank_payment(db, incoming).await?;
    Ok(transaction)
}

fn posting(account: &str, side: PostingSide, amount_minor: i64) -> PostingDraft {
    PostingDraft {
        account_id: account.to_owned(),
        side,
        amount_minor,
    }
}
