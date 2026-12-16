use belladonna::finance::{
    CashFlow, Category, Error, Mcc, MccSummary, Period, ProductGroup, ProductSummary, Purchase,
    Result, Store,
};
use chrono::NaiveDate;
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{Value, json};
use std::{path::PathBuf, process::ExitCode};

const SCHEMA_VERSION: u8 = 3;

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

#[derive(clap::Args)]
struct Dates {
    /// Первый день включительно (ГГГГ-ММ-ДД).
    #[arg(long)]
    from: NaiveDate,
    /// Последний день включительно (ГГГГ-ММ-ДД).
    #[arg(long)]
    to: NaiveDate,
}

impl Dates {
    fn period(&self) -> Result<Period> {
        Period::new(self.from, self.to)
    }
}

#[derive(Subcommand)]
enum Command {
    /// Создать каталоги raw/{tbank,ozon,fns,portfolio} и файл `rules.toml`.
    Init,
    /// Выгрузить фискальные документы в raw/fns после входа в Firefox.
    #[cfg(feature = "fns-export")]
    FnsExport {
        /// Первый день включительно (ГГГГ-ММ-ДД). Без фильтра — вся история.
        #[arg(long)]
        from: Option<NaiveDate>,
    },
    /// Пересобрать снимок Parquet из всех выгрузок в raw.
    #[command(alias = "rebuild")]
    Import,
    /// Прочитать готовый снимок и сгруппировать покупки.
    Report,
    /// Покупки по MCC: количество, сумма и доля расходов в каждой валюте.
    Mcc(Dates),
    /// Доходы, расходы, сбережения и их доля в доходах по валютам.
    #[command(visible_alias = "savings")]
    Cashflow(Dates),
    /// Расходы по видам товаров из сверенных чеков до возвратов.
    Products(Dates),
    /// Список покупок одного MCC в хронологическом порядке.
    Purchases {
        #[command(flatten)]
        dates: Dates,
        /// Четыре цифры или none для покупок без кода.
        #[arg(long)]
        mcc: String,
    },
    /// Остатки и рыночная стоимость по счетам и активам.
    Positions {
        /// Момент оценки с часовым смещением (RFC 3339). По умолчанию — сейчас.
        #[arg(long)]
        at: Option<chrono::DateTime<chrono::FixedOffset>>,
        /// Валюта прямых котировок.
        #[arg(long, default_value = "RUB")]
        currency: String,
    },
}

#[derive(Serialize)]
#[serde(untagged)]
enum Output {
    Mcc(Vec<MccSummary>),
    Cashflow(Vec<CashFlow>),
    Purchases(Vec<Purchase>),
    Products(Vec<ProductSummary>),
    Other(Value),
}

impl Output {
    fn print(&self) {
        match self {
            Self::Other(value) => println!("{value:#}"),
            Self::Mcc(rows) if !rows.is_empty() => {
                println!("MCC       Покупок             Сумма       Доля");
                for row in rows {
                    println!(
                        "{:<9} {:>7} {:>14} {} {:>8.2}%",
                        row.mcc.as_ref().map_or("без MCC", Mcc::as_str),
                        row.purchases,
                        row.spent,
                        row.currency,
                        row.share_percent
                    );
                }
            }
            Self::Cashflow(rows) if !rows.is_empty() => {
                for r in rows {
                    let rate = r.savings_rate_percent.map_or_else(
                        || "нет положительного дохода".to_owned(),
                        |v| format!("{v:.2}%"),
                    );
                    println!(
                        "{} · Доходы: {}  Расходы: {}  Сбережения: {}  Норма: {rate}",
                        r.currency, r.income, r.expenses, r.savings
                    );
                    println!(
                        "  Покупки: {}  Возвраты: {}  Комиссии: {}  Налоги: {}",
                        r.purchases, r.refunds, r.fees, r.taxes
                    );
                    println!(
                        "  Не учтены: переводы на счёт {} и со счёта {}, прочие списания {}",
                        r.transfers_in, r.transfers_out, r.unclassified_out
                    );
                }
            }
            Self::Products(rows) if !rows.is_empty() => {
                println!("Позиций           Сумма      Вид товара");
                for r in rows {
                    let label = match &r.group {
                        ProductGroup::Matched(key) if key.dictionary == key.retrieval => {
                            key.dictionary.to_owned()
                        }
                        ProductGroup::Matched(key) => {
                            format!("{} / {}", key.dictionary, key.retrieval)
                        }
                        ProductGroup::Unrecognized(title) => {
                            let name = title.as_deref().unwrap_or("без названия");
                            format!(
                                "? {}",
                                name.chars().filter(|c| !c.is_control()).collect::<String>()
                            )
                        }
                    };
                    println!("{:>7}  {:>14} {}  {label}", r.lines, r.spent, r.currency);
                }
            }
            Self::Purchases(rows) if !rows.is_empty() => {
                for r in rows {
                    let label = r
                        .description
                        .as_deref()
                        .or_else(|| r.category.as_ref().map(Category::as_str))
                        .unwrap_or("—");
                    let label: String = label.chars().filter(|c| !c.is_control()).collect();
                    println!(
                        "{}  {:>12} {}  {}",
                        r.occurred_at.to_rfc3339(),
                        r.amount,
                        r.currency,
                        label
                    );
                }
            }
            _ => println!("За выбранный период нет подходящих операций."),
        }
    }
}

fn execute(args: Cli) -> Result<Output> {
    let directory = args
        .data_dir
        .or_else(belladonna::default_data_directory)
        .ok_or(Error::Invalid("Укажите каталог данных через --data-dir"))?;
    let store = Store::new(&directory);
    match args.command {
        Command::Init => {
            store.init()?;
            Ok(Output::Other(
                json!({"raw":directory.join("raw"), "rules":directory.join("rules.toml")}),
            ))
        }
        #[cfg(feature = "fns-export")]
        Command::FnsExport { from } => {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let result = runtime.block_on(async {
                let cancel = tokio_util::sync::CancellationToken::new();
                let export = store.export_fns(from, &cancel);
                tokio::pin!(export);
                tokio::select! {
                    result = &mut export => result,
                    signal = tokio::signal::ctrl_c() => {
                        cancel.cancel();
                        let result = export.await;
                        signal?;
                        result
                    }
                }
            })?;
            Ok(Output::Other(serde_json::to_value(result)?))
        }
        Command::Mcc(dates) => Ok(Output::Mcc(store.by_mcc(dates.period()?)?)),
        Command::Cashflow(dates) => Ok(Output::Cashflow(store.cashflow(dates.period()?)?)),
        Command::Products(dates) => Ok(Output::Products(store.by_product(dates.period()?)?)),
        Command::Purchases { dates, mcc } => {
            let code = (mcc != "none").then(|| Mcc::from(mcc));
            Ok(Output::Purchases(
                store.purchases_by_mcc(dates.period()?, code.as_ref())?,
            ))
        }
        Command::Positions { at, currency } => Ok(Output::Other(serde_json::to_value(
            store.positions(currency, at)?,
        )?)),
        Command::Import => Ok(Output::Other(serde_json::to_value(store.rebuild()?)?)),
        Command::Report => Ok(Output::Other(serde_json::to_value(store.report()?)?)),
    }
}

fn main() -> ExitCode {
    let args = Cli::parse();
    let format = args.format;
    match execute(args) {
        Ok(data) => {
            match format {
                Format::Json => {
                    println!("{}", json!({"schema_version":SCHEMA_VERSION, "data":data}));
                }
                Format::Text => data.print(),
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            match format {
                Format::Json => println!(
                    "{}",
                    json!({"schema_version":SCHEMA_VERSION,"error":{"message":error.to_string()}})
                ),
                Format::Text => eprintln!("{error}"),
            }
            ExitCode::FAILURE
        }
    }
}
