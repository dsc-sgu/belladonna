use belladona::application::Application;
use belladona::{Error, Result};
use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Белладона — локальный агрегатор трат")]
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
    Init,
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

fn default_directory() -> Option<PathBuf> {
    for name in ["XDG_DATA_HOME", "LOCALAPPDATA"] {
        if let Some(path) = std::env::var_os(name).filter(|path| !path.is_empty()) {
            return Some(PathBuf::from(path).join("belladona"));
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let directory = if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/share"
    };
    Some(home.join(directory).join("belladona"))
}

async fn execute(cli: Cli) -> Result<Value> {
    let directory = cli
        .data_dir
        .or_else(default_directory)
        .ok_or(Error::Invalid("Укажите каталог данных через --data-dir"))?;
    let app = Application::open(&directory, matches!(cli.command, Command::Init)).await?;
    match cli.command {
        Command::Init => Ok(json!({"schema_version": app.schema_version().await?})),
        Command::Connections { command } => match command {
            Connections::Add { provider } => {
                let id = match provider {
                    Provider::Fns { name, account_id } => {
                        app.add_archive(&name, &account_id).await?
                    }
                    Provider::FnsLive { name, phone } => app.add_live_fns(&name, &phone).await?,
                    Provider::Json { name, output } => app.add_json(&name, &output).await?,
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

async fn wait_for_cli_run(app: &Application) -> Result<belladona::application::RunStatus> {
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

#[tokio::main]
async fn main() -> ExitCode {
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
