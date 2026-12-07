#[path = "cli/economy.rs"]
mod economy_cli;
#[path = "cli/ledger.rs"]
mod ledger_cli;
#[path = "cli/prices.rs"]
mod prices_cli;

use belladonna::application::Application;
use belladonna::{Error, Result};
use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Белладонна — локальный агрегатор трат")]
struct Cli {
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Subcommand)]
enum Command {
    Reminders {
        #[command(subcommand)]
        command: Reminders,
    },
    Gui {
        #[command(subcommand)]
        command: Gui,
    },
    #[cfg(target_os = "windows")]
    #[command(hide = true)]
    ReminderOpen {
        uri: String,
    },
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    ReminderAction,

    Init,
    Ledger {
        #[command(subcommand)]
        command: ledger_cli::Ledger,
    },
    Purchases {
        #[command(subcommand)]
        command: Purchases,
    },
    /// История цен по точному названию позиции чека.
    Prices(prices_cli::Prices),
    Counterparties {
        #[command(subcommand)]
        command: Counterparties,
    },
    Obligations {
        #[command(subcommand)]
        command: Obligations,
    },
    Payments {
        #[command(subcommand)]
        command: Payments,
    },
    Documents {
        #[command(subcommand)]
        command: Documents,
    },
    Connections {
        #[command(subcommand)]
        command: Connections,
    },
    Import {
        #[command(subcommand)]
        command: Import,
    },
    Sync {
        #[command(subcommand)]
        command: Sync,
    },
}

#[derive(Subcommand)]
enum Purchases {
    List {
        #[arg(long)]
        archived: bool,
    },
    Show {
        #[arg(long)]
        id: String,
    },
    Archive {
        #[arg(long)]
        id: String,
        #[arg(long)]
        expected_revision: i64,
    },
    Record {
        #[arg(long)]
        input: PathBuf,
    },
    LinkEvidence {
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
    },
    #[command(flatten)]
    Tools(economy_cli::PurchaseTools),
}

#[derive(Subcommand)]
enum Counterparties {
    Record {
        #[arg(long)]
        name: String,
    },
}

#[derive(Subcommand)]
enum Obligations {
    Record {
        #[arg(long)]
        input: PathBuf,
    },
    Show {
        #[arg(long)]
        id: String,
    },
}

#[derive(Subcommand)]
enum Payments {
    Record {
        #[arg(long)]
        input: PathBuf,
    },
    Settle {
        #[arg(long)]
        id: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        preview: bool,
    },
    #[command(flatten)]
    Tools(economy_cli::PaymentTools),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SettlementInput {
    command_id: String,
    payment_revision: i64,
    recognition: Option<belladonna::application::SettlementRecognitionDraft>,
    parts: Vec<SettlementPartInput>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SettlementPartInput {
    Repayment(belladonna::application::RepaymentPart),
}

#[derive(Subcommand)]
enum Documents {
    Show {
        #[arg(long)]
        id: String,
    },
}

#[derive(Subcommand)]
enum Reminders {
    Show,
    Preview {
        cron: String,
        #[arg(long, default_value_t = 3)]
        count: usize,
    },
    Set {
        cron: String,
    },
    Enable,
    Disable,
    Tick,
}

#[derive(Subcommand)]
enum Gui {
    Open,
}

#[derive(Subcommand)]
enum Connections {
    Add {
        #[command(subcommand)]
        provider: Provider,
    },
    List,
    Select {
        #[arg(required_unless_present = "none", conflicts_with = "none")]
        ids: Vec<String>,
        #[arg(long)]
        none: bool,
    },
}

#[derive(Subcommand)]
enum Provider {
    Ofx {
        #[arg(long)]
        name: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        csv: Option<PathBuf>,
    },
    Fns {
        #[arg(long)]
        name: String,
        #[arg(long)]
        account_id: String,
    },
    FnsLive {
        #[arg(long)]
        name: String,
        #[arg(long)]
        phone: String,
    },
    Json {
        #[arg(long)]
        name: String,
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum Import {
    FnsArchive {
        #[arg(long)]
        connection: String,
        #[arg(long)]
        input: PathBuf,
    },
}

#[derive(Subcommand)]
enum Sync {
    Run,
    Status { run_id: Option<String> },
}

async fn execute(cli: Cli) -> Result<Value> {
    #[cfg(target_os = "windows")]
    if let Command::ReminderOpen { uri } = &cli.command {
        belladonna::application::activate_notification(uri)?;
        return Ok(Value::Null);
    }
    let directory = cli
        .data_dir
        .or_else(belladonna::application::default_data_directory)
        .ok_or(Error::Invalid("Укажите каталог данных через --data-dir"))?;
    let directory = std::path::absolute(directory)?;
    if matches!(cli.command, Command::Gui { command: Gui::Open }) {
        belladonna::application::open_window(&directory)?;
        return Ok(json!({"opened": true}));
    }
    #[cfg(target_os = "linux")]
    if matches!(cli.command, Command::ReminderAction) {
        belladonna::application::run_notification_action(&directory)?;
        return Ok(Value::Null);
    }
    if let Command::Reminders {
        command: Reminders::Preview { cron, count },
    } = &cli.command
    {
        return Ok(serde_json::to_value(Application::preview_schedule(
            cron,
            chrono::Utc::now(),
            belladonna::application::system_timezone()?,
            *count,
        )?)?);
    }
    if let Command::Prices(args) = cli.command {
        return prices_cli::execute(&directory, args).await;
    }
    let app = Application::open(&directory, matches!(cli.command, Command::Init)).await?;
    match cli.command {
        Command::Gui { .. } => Err(Error::DesktopUnavailable),
        Command::Prices(_) => unreachable!(),
        #[cfg(target_os = "windows")]
        Command::ReminderOpen { .. } => Err(Error::DesktopUnavailable),
        #[cfg(target_os = "linux")]
        Command::ReminderAction => Err(Error::DesktopUnavailable),
        Command::Reminders { command } => execute_reminders(&app, command).await,
        Command::Init => Ok(json!({"schema_version": app.schema_version().await?})),
        Command::Ledger { command } => ledger_cli::execute(&app, command).await,
        Command::Purchases { command } => execute_purchases(&app, command).await,
        Command::Counterparties {
            command: Counterparties::Record { name },
        } => Ok(json!({"id": app.register_counterparty(&name).await?})),
        Command::Obligations { command } => execute_obligations(&app, command).await,
        Command::Payments { command } => execute_payments(&app, command).await,
        Command::Documents {
            command: Documents::Show { id },
        } => Ok(serde_json::to_value(app.get_document(&id).await?)?),
        Command::Connections { command } => match command {
            Connections::Add { provider } => {
                let id = match provider {
                    Provider::Fns { name, account_id } => {
                        app.add_archive(&name, &account_id).await?
                    }
                    Provider::FnsLive { name, phone } => app.add_live_fns(&name, &phone).await?,
                    Provider::Json { name, output } => app.add_json(&name, &output).await?,
                    Provider::Ofx { name, input, csv } => {
                        app.add_ofx_connection_with_csv(&name, &input, csv.as_deref())
                            .await?
                    }
                };
                Ok(json!({"connection_id": id}))
            }
            Connections::List => Ok(serde_json::to_value(app.list_connections().await?)?),
            Connections::Select { ids, .. } => {
                app.set_selected_connections(&ids).await?;
                Ok(json!({"selected": ids}))
            }
        },
        Command::Import {
            command: Import::FnsArchive { connection, input },
        } => app.import_archive(&connection, &input).await,
        Command::Sync { command: Sync::Run } => {
            Ok(serde_json::to_value(wait_for_cli_run(&app).await?)?)
        }
        Command::Sync {
            command: Sync::Status { run_id },
        } => Ok(serde_json::to_value(
            app.get_sync_status(run_id.as_deref()).await?,
        )?),
    }
}

async fn execute_purchases(app: &Application, command: Purchases) -> Result<Value> {
    match command {
        Purchases::Tools(command) => economy_cli::purchases(app, command).await,
        Purchases::List { archived: false } => {
            Ok(serde_json::to_value(app.get_purchase_history().await?)?)
        }
        Purchases::List { archived: true } => {
            Ok(serde_json::to_value(app.get_archived_purchases().await?)?)
        }
        Purchases::Show { id } => Ok(serde_json::to_value(app.get_purchase(&id).await?)?),
        Purchases::Archive {
            id,
            expected_revision,
        } => {
            app.archive_purchase(&id, expected_revision).await?;
            Ok(json!({"id":id}))
        }
        Purchases::Record { input } => {
            let draft = serde_json::from_slice(&tokio::fs::read(input).await?)?;
            Ok(serde_json::to_value(app.record_purchase(draft).await?)?)
        }
        Purchases::LinkEvidence { id, input } => {
            let draft = serde_json::from_slice(&tokio::fs::read(input).await?)?;
            Ok(serde_json::to_value(
                app.confirm_evidence_links(&id, draft).await?,
            )?)
        }
    }
}

async fn execute_obligations(app: &Application, command: Obligations) -> Result<Value> {
    let result = match command {
        Obligations::Record { input } => {
            let draft = serde_json::from_slice(&tokio::fs::read(input).await?)?;
            app.register_obligation(draft).await?
        }
        Obligations::Show { id } => app.get_obligation(&id).await?,
    };
    Ok(serde_json::to_value(result)?)
}

async fn execute_payments(app: &Application, command: Payments) -> Result<Value> {
    match command {
        Payments::Tools(command) => economy_cli::payments(app, command).await,
        Payments::Record { input } => {
            let draft = serde_json::from_slice(&tokio::fs::read(input).await?)?;
            Ok(serde_json::to_value(app.register_payment(draft).await?)?)
        }
        Payments::Settle { id, input, preview } => {
            let input: SettlementInput = serde_json::from_slice(&tokio::fs::read(input).await?)?;
            let draft = belladonna::application::SettlementDraft {
                command_id: input.command_id,
                payment_revision: input.payment_revision,
                parts: input
                    .parts
                    .into_iter()
                    .map(|part| match part {
                        SettlementPartInput::Repayment(draft) => draft,
                    })
                    .collect(),
            };
            if let Some(recognition) = input.recognition {
                return if preview {
                    ledger_cli::value(
                        app.preview_settlement_with_recognition(&id, &draft, &recognition)
                            .await?,
                    )
                } else {
                    ledger_cli::value(
                        app.confirm_settlement_with_recognition(&id, &draft, &recognition)
                            .await?,
                    )
                };
            }
            if preview {
                Ok(serde_json::to_value(
                    app.preview_settlement(&id, draft).await?,
                )?)
            } else {
                Ok(serde_json::to_value(
                    app.confirm_settlement(&id, draft).await?,
                )?)
            }
        }
    }
}

async fn execute_reminders(app: &Application, command: Reminders) -> Result<Value> {
    use belladonna::application::{DesktopNotifier, system_timezone};
    let schedule = match command {
        Reminders::Show => {
            let schedule = app.get_reminder_schedule().await?;
            return Ok(
                json!({"cron": schedule.cron, "enabled": schedule.enabled, "timezone": system_timezone()?.to_string()}),
            );
        }
        Reminders::Preview { cron, count } => {
            return Ok(serde_json::to_value(Application::preview_schedule(
                &cron,
                chrono::Utc::now(),
                system_timezone()?,
                count,
            )?)?);
        }
        Reminders::Set { cron } => app.save_reminder_schedule(&cron).await?,
        Reminders::Enable => app.set_reminders_enabled(true).await?,
        Reminders::Disable => app.set_reminders_enabled(false).await?,
        Reminders::Tick => {
            let shown = app
                .reminder_tick(chrono::Utc::now(), system_timezone()?, &DesktopNotifier)
                .await?;
            return Ok(json!({"shown": shown}));
        }
    };
    Ok(serde_json::to_value(schedule)?)
}

async fn wait_for_cli_run(app: &Application) -> Result<belladonna::application::RunStatus> {
    let id = app.start_sync().await?;
    tokio::select! {
        result = app.wait_for_sync(&id) => result,
        signal = tokio::signal::ctrl_c() => {
            signal?;
            app.cancel_sync(&id).await?;
            app.wait_for_sync(&id).await
        }
    }
}

fn requests_json() -> bool {
    let mut args = std::env::args_os().skip(1);
    while let Some(argument) = args.next() {
        if argument == "--" {
            return false;
        }
        if argument == "--format=json"
            || (argument == "--format" && args.next().is_some_and(|value| value == "json"))
        {
            return true;
        }
    }
    false
}

fn main() -> ExitCode {
    #[cfg(unix)]
    {
        // SAFETY: this is the entry point, before the runtime or any other thread starts.
        // The coordinator owns SIGINT so it can persist the interrupted run.
        unsafe { std::env::set_var("PLAYWRIGHT_NO_SIGNAL_HANDLER", "1") };
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(run_cli())
}

async fn run_cli() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            if requests_json() {
                println!(
                    "{}",
                    json!({"schema_version": 1, "error": {
                        "code": "invalid_arguments", "message": "Некорректные аргументы команды", "details": {}
                    }})
                );
            }
            let _ = error.print();
            return ExitCode::from(2);
        }
    };
    let format = cli.format;
    let waits_for_sync = matches!(cli.command, Command::Sync { command: Sync::Run });
    match execute(cli).await {
        Ok(data) => {
            if format == Format::Json {
                println!("{}", json!({"schema_version": 1, "data": data}));
            } else {
                println!("{data:#}");
            }
            let code = if waits_for_sync {
                match data["state"].as_str() {
                    Some("partial") => 3,
                    Some("interrupted") => 130,
                    Some("succeeded") => 0,
                    _ => 1,
                }
            } else {
                0
            };
            ExitCode::from(code)
        }
        Err(error) => {
            if format == Format::Json {
                println!(
                    "{}",
                    json!({"schema_version": 1, "error": error.response()})
                );
            } else {
                eprintln!("{error}");
            }
            ExitCode::from(error.exit_code())
        }
    }
}
