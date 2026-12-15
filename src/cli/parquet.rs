use belladonna::finance::{Error, Result, Store};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(
    version,
    about = "Белладонна — локальные отчёты по банковским выпискам"
)]
struct Cli {
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Subcommand)]
enum Command {
    /// Создать каталоги raw/{tbank,ozon,fns} и файл `rules.toml`.
    Init,
    /// Пересобрать `operations.parquet` из всех выгрузок в raw.
    #[command(alias = "rebuild")]
    Import,
    /// Прочитать готовый снимок и сгруппировать покупки.
    Report,
}

fn execute(args: Cli) -> Result<Value> {
    let directory = args
        .data_dir
        .or_else(belladonna::default_data_directory)
        .ok_or(Error::Invalid("Укажите каталог данных через --data-dir"))?;
    let store = Store::new(&directory);
    match args.command {
        Command::Init => {
            store.init()?;
            Ok(json!({"raw":directory.join("raw"), "rules":directory.join("rules.toml")}))
        }
        Command::Import => Ok(serde_json::to_value(store.rebuild()?)?),
        Command::Report => Ok(serde_json::to_value(store.report()?)?),
    }
}

pub(super) fn main() -> ExitCode {
    let args = Cli::parse();
    let format = args.format;
    match execute(args) {
        Ok(data) => {
            match format {
                Format::Json => println!("{}", json!({"schema_version":1, "data":data})),
                Format::Text => println!("{data:#}"),
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            match format {
                Format::Json => println!(
                    "{}",
                    json!({"schema_version":1,"error":{"message":error.to_string()}})
                ),
                Format::Text => eprintln!("{error}"),
            }
            ExitCode::FAILURE
        }
    }
}
