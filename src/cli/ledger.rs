use belladonna::application::{Application, ManualTransactionChange, ManualTransactionChangeDraft};
use belladonna::{Error, Result};
use clap::Subcommand;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub(super) enum Ledger {
    Books {
        #[command(subcommand)]
        command: Books,
    },
    Accounts {
        #[command(subcommand)]
        command: Accounts,
    },
    BankEntries {
        #[command(subcommand)]
        command: BankEntries,
    },
    Postings {
        #[command(subcommand)]
        command: Postings,
    },
    Transactions {
        #[command(subcommand)]
        command: Transactions,
    },
    Periods {
        #[command(subcommand)]
        command: Periods,
    },
    Refunds {
        #[command(subcommand)]
        command: Refunds,
    },
    Transfers {
        #[command(subcommand)]
        command: Transfers,
    },
    Report {
        #[arg(long)]
        book: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
    },
    /// Сравнить долю сбережений за два периода по проведённым операциям.
    ///
    /// `savings_rate` выражена долей (0,25 = 25 %), изменение и вклады в процентных пунктах.
    SavingsRate(SavingsRateArgs),
}

#[derive(clap::Args)]
pub(super) struct SavingsRateArgs {
    #[arg(long)]
    book: String,
    /// Начало базового периода (ГГГГ-ММ-ДД, включительно).
    #[arg(long)]
    base_from: String,
    /// Конец базового периода (ГГГГ-ММ-ДД, включительно).
    #[arg(long)]
    base_to: String,
    /// Начало сравниваемого периода (ГГГГ-ММ-ДД, включительно).
    #[arg(long)]
    comparison_from: String,
    /// Конец сравниваемого периода (ГГГГ-ММ-ДД, включительно).
    #[arg(long)]
    comparison_to: String,
}

#[derive(Subcommand)]
pub(super) enum Books {
    Create {
        #[arg(long)]
        name: String,
    },
    List,
}

#[derive(Subcommand)]
pub(super) enum Accounts {
    Configure {
        #[arg(long)]
        input: PathBuf,
    },
    List {
        #[arg(long)]
        book: String,
        #[arg(long)]
        include_archived: bool,
    },
    Balance {
        #[arg(long)]
        account: String,
        #[arg(long)]
        through: String,
    },
    MapBank {
        #[arg(long)]
        book: String,
        #[arg(long)]
        bank_account: String,
        #[arg(long)]
        account: String,
    },
    PostSaved {
        #[arg(long)]
        book: String,
        #[arg(long)]
        bank_account: String,
        #[arg(long)]
        input: PathBuf,
    },
    Start {
        #[arg(long)]
        account: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        preview: bool,
    },
    Archive {
        #[arg(long)]
        book: String,
        #[arg(long)]
        account: String,
    },
}

#[derive(Subcommand)]
pub(super) enum BankEntries {
    List,
    Sources {
        #[arg(long)]
        id: String,
    },
    Allocate {
        #[arg(long)]
        book: String,
        #[arg(long)]
        bank_entry: String,
        #[arg(long)]
        input: PathBuf,
    },
    AllocationHistory {
        #[arg(long)]
        book: String,
        #[arg(long)]
        bank_entry: String,
    },
}

#[derive(Subcommand)]
pub(super) enum Postings {
    Reconcile {
        #[arg(long)]
        book: String,
        #[arg(long)]
        posting: String,
        #[arg(long)]
        bank_entry: String,
    },
}

#[derive(Subcommand)]
pub(super) enum Transactions {
    Create {
        #[arg(long)]
        input: PathBuf,
    },
    List {
        #[arg(long)]
        book: String,
    },
    Sources {
        #[arg(long)]
        book: String,
        #[arg(long)]
        id: String,
    },
    History {
        #[arg(long)]
        book: String,
        #[arg(long)]
        id: String,
    },
    Edit {
        #[arg(long)]
        book: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        preview: bool,
    },
    Void {
        #[arg(long)]
        book: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        preview: bool,
    },
}

#[derive(Subcommand)]
pub(super) enum Periods {
    Close {
        #[arg(long)]
        book: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
    },
    Reopen {
        #[arg(long)]
        book: String,
        #[arg(long)]
        period: String,
    },
}

#[derive(Subcommand)]
pub(super) enum Refunds {
    Confirm {
        #[arg(long)]
        book: String,
        #[arg(long)]
        bank_entry: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        preview: bool,
    },
}

#[derive(Subcommand)]
pub(super) enum Transfers {
    Confirm {
        #[arg(long)]
        book: String,
        #[arg(long)]
        outgoing: String,
        #[arg(long)]
        input: PathBuf,
    },
    Show {
        #[arg(long)]
        book: String,
        #[arg(long)]
        outgoing: String,
    },
}

pub(super) async fn execute(app: &Application, command: Ledger) -> Result<Value> {
    match command {
        Ledger::Books {
            command: Books::Create { name },
        } => value(app.create_book(&name).await?),
        Ledger::Books {
            command: Books::List,
        } => value(app.get_books().await?),
        Ledger::Accounts { command } => accounts(app, command).await,
        Ledger::Transactions { command } => transactions(app, command).await,
        Ledger::BankEntries {
            command: BankEntries::List,
        } => value(app.list_bank_entries().await?),
        Ledger::BankEntries {
            command: BankEntries::Sources { id },
        } => value(app.get_bank_entry_sources(&id).await?),
        Ledger::BankEntries {
            command:
                BankEntries::Allocate {
                    book,
                    bank_entry,
                    input,
                },
        } => value(
            app.confirm_bank_allocation(&book, &bank_entry, &read(&input).await?)
                .await?,
        ),
        Ledger::BankEntries {
            command: BankEntries::AllocationHistory { book, bank_entry },
        } => value(app.get_bank_allocation_history(&book, &bank_entry).await?),
        Ledger::Postings {
            command:
                Postings::Reconcile {
                    book,
                    posting,
                    bank_entry,
                },
        } => {
            let at = app
                .reconcile_bank_posting(&book, &posting, &bank_entry)
                .await?;
            Ok(json!({"posting_id":posting, "bank_entry_id":bank_entry, "reconciled_at":at}))
        }
        Ledger::Periods {
            command: Periods::Close { book, from, to },
        } => Ok(json!({"id":app.close_accounting_period(&book, &from, &to).await?})),
        Ledger::Periods {
            command: Periods::Reopen { book, period },
        } => {
            app.reopen_accounting_period(&book, &period).await?;
            Ok(json!({"id":period, "status":"open"}))
        }
        Ledger::Refunds {
            command:
                Refunds::Confirm {
                    book,
                    bank_entry,
                    input,
                    preview,
                },
        } => {
            let draft = read(&input).await?;
            if preview {
                value(app.preview_bank_refund(&book, &bank_entry, &draft).await?)
            } else {
                Ok(json!({"id":app.confirm_bank_refund(&book, &bank_entry, &draft).await?}))
            }
        }
        Ledger::Transfers {
            command:
                Transfers::Confirm {
                    book,
                    outgoing,
                    input,
                },
        } => value(
            app.confirm_own_transfer(&book, &outgoing, &read(&input).await?)
                .await?,
        ),
        Ledger::Transfers {
            command: Transfers::Show { book, outgoing },
        } => value(app.get_own_transfer(&book, &outgoing).await?),
        Ledger::Report { book, from, to } => {
            value(app.get_book_expense_report(&book, &from, &to).await?)
        }
        Ledger::SavingsRate(args) => savings_rate(app, args).await,
    }
}

async fn savings_rate(app: &Application, args: SavingsRateArgs) -> Result<Value> {
    value(
        app.get_book_savings_rate(
            &args.book,
            [&args.base_from, &args.base_to],
            [&args.comparison_from, &args.comparison_to],
        )
        .await?,
    )
}

async fn accounts(app: &Application, command: Accounts) -> Result<Value> {
    match command {
        Accounts::Configure { input } => value(app.configure_account(read(&input).await?).await?),
        Accounts::List {
            book,
            include_archived,
        } => value(app.get_ledger_accounts(&book, include_archived).await?),
        Accounts::Balance { account, through } => {
            Ok(json!({"balance_minor":app.account_balance(&account, &through).await?}))
        }
        Accounts::MapBank {
            book,
            bank_account,
            account,
        } => {
            app.map_bank_account(&book, &bank_account, &account).await?;
            Ok(json!({"bank_account_id":bank_account, "account_id":account}))
        }
        Accounts::PostSaved {
            book,
            bank_account,
            input,
        } => {
            let ids: Vec<String> = read(&input).await?;
            let entries = app.list_bank_entries().await?;
            if !ids.iter().all(|id| {
                entries
                    .iter()
                    .any(|entry| entry.id == *id && entry.bank_account_id == bank_account)
            }) {
                return Err(Error::Invalid(
                    "Строки должны принадлежать выбранному банковскому счёту",
                ));
            }
            value(app.post_saved_bank_entries(&book, &ids).await?)
        }
        Accounts::Start {
            account,
            input,
            preview,
        } => {
            let draft = read(&input).await?;
            if preview {
                value(
                    app.preview_account_history_extension(&account, &draft)
                        .await?,
                )
            } else {
                value(app.extend_account_history(&account, &draft).await?)
            }
        }
        Accounts::Archive { book, account } => {
            app.archive_ledger_account(&book, &account).await?;
            Ok(json!({"id":account}))
        }
    }
}

async fn transactions(app: &Application, command: Transactions) -> Result<Value> {
    match command {
        Transactions::Create { input } => {
            Ok(json!({"id":app.create_manual_transaction(read(&input).await?).await?}))
        }
        Transactions::List { book } => value(app.book_journal(&book).await?),
        Transactions::Sources { book, id } => value(app.get_transaction_sources(&book, &id).await?),
        Transactions::History { book, id } => {
            value(app.get_manual_transaction_history(&book, &id).await?)
        }
        Transactions::Edit {
            book,
            id,
            input,
            preview,
        } => change_transaction(app, &book, &id, &input, false, preview).await,
        Transactions::Void {
            book,
            id,
            input,
            preview,
        } => change_transaction(app, &book, &id, &input, true, preview).await,
    }
}

async fn change_transaction(
    app: &Application,
    book: &str,
    id: &str,
    input: &Path,
    cancel: bool,
    preview: bool,
) -> Result<Value> {
    let draft: ManualTransactionChangeDraft = read(input).await?;
    if matches!(draft.change, ManualTransactionChange::Cancel { .. }) != cancel {
        return Err(Error::Invalid(
            "Тип изменения в файле не отвечает выбранной команде",
        ));
    }
    if preview {
        value(
            app.preview_manual_transaction_change(book, id, &draft)
                .await?,
        )
    } else {
        value(app.change_manual_transaction(book, id, &draft).await?)
    }
}

pub(super) async fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&tokio::fs::read(path).await?)?)
}

pub(super) fn value(result: impl Serialize) -> Result<Value> {
    Ok(serde_json::to_value(result)?)
}
