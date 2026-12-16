//! Локальный снимок банковских операций и аналитика без постоянной БД.
mod analytics;
mod decimal;
#[cfg(feature = "fns-export")]
mod fns_export;
mod input;
mod model;
mod portfolio;
mod positions;
#[cfg(feature = "products")]
mod products;
mod receipts;
mod snapshot;
mod types;

pub use analytics::{CashFlow, MccSummary, Period, Purchase, ReceiptLink};
#[cfg(feature = "fns-export")]
pub use fns_export::FnsExport;
pub use model::{Movement, MovementKind, Operation, OperationKind, Trade};
pub use portfolio::{Account, AccountKind, Asset, AssetKind, Portfolio, Price};
pub use positions::{Position, Valuation};
#[cfg(feature = "products")]
pub use products::{ProductGroup, ProductKey, ProductSummary};
pub use receipts::{Item, Receipt};
pub use rust_decimal::Decimal;
pub use types::{
    AccountId, AccountNumber, AssetId, BankId, Category, ExternalId, Mcc, OperationId,
    PurchaseClass, ReceiptId, Ticker, TradeId,
};

use duckdb::Connection;
use serde::Serialize;
use std::{fs, io::Write, path::PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] duckdb::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Rules(#[from] toml::de::Error),
    #[error(transparent)]
    Ofx(#[from] tbank::ofx::FileError),
    #[error(transparent)]
    Csv(#[from] tbank::csv::FileError),
    #[error(transparent)]
    Pdf(#[from] tbank::pdf::FileError),
    #[error(transparent)]
    Tbank(#[from] tbank::BuildError),
    #[error(transparent)]
    OzonPdf(#[from] ozon::pdf::FileError),
    #[error(transparent)]
    Ozon(#[from] ozon::BuildError),
    #[error(transparent)]
    Fns(#[from] fns::Error),
}

#[derive(Debug, Serialize)]
pub struct Total<G> {
    pub currency: AssetId,
    pub group: Option<G>,
    pub spent: Decimal,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub operations: i64,
    pub movements: i64,
    /// Чеки, прикреплённые к банковским покупкам и возвратам.
    pub receipts: i64,
    /// Все уникальные чеки ФНС, в том числе без операции.
    pub total_receipts: i64,
    pub unreconciled: i64,
    pub by_mcc: Vec<Total<Mcc>>,
    pub by_category: Vec<Total<Category>>,
    pub by_class: Vec<Total<PurchaseClass>>,
}

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Создаёт каталоги источников и пример правил, не затирая настройки.
    ///
    /// # Errors
    /// Не удалось создать каталог или файл правил.
    pub fn init(&self) -> Result<()> {
        for dir in ["raw/tbank", "raw/ozon", "raw/fns", "raw/portfolio", "data"] {
            fs::create_dir_all(self.root.join(dir))?;
        }
        match fs::File::create_new(self.root.join("rules.toml")) {
            Ok(mut file) => file.write_all(include_bytes!("rules.toml"))?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    /// Путь к операциям текущего снимка; после новой публикации может измениться.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        snapshot::current(&self.root.join("data"))
            .unwrap_or_else(|_| self.root.join("data"))
            .join("operations.parquet")
    }

    /// Собирает все выписки заново под блокировкой одного писателя.
    /// Старый снимок заменяется только после проверки всех пяти файлов.
    ///
    /// # Errors
    /// Нет ни движений, ни чеков, конфликт исходных данных, занят каталог или ошибка ввода-вывода.
    pub fn rebuild(&self) -> Result<Report> {
        self.rebuild_with(Portfolio::default())
    }

    /// Дополняет файлы из `raw` нормализованными данными в памяти на одну пересборку.
    /// Для воспроизводимого импорта сохраните источник в `raw/portfolio` или передавайте его каждый раз.
    ///
    /// # Errors
    /// Ошибки чтения, записи, противоречивые записи и неизвестные счета или активы.
    pub fn rebuild_with(&self, portfolio: Portfolio) -> Result<Report> {
        self.init()?;
        let data = self.root.join("data");
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data.join("import.lock"))?;
        fs2::FileExt::try_lock_exclusive(&lock)?;
        snapshot::publish(&data, &input::load(&self.root, portfolio)?)
    }

    /// Возвращает локальный сеанс с представлениями `movements`, `receipts`, `receipt_items` и `purchases`.
    ///
    /// # Errors
    /// Снимок отсутствует или не читается.
    pub fn connection(&self) -> Result<Connection> {
        snapshot::open(&snapshot::current(&self.root.join("data"))?)
    }

    /// Группирует покупки отдельно для каждой валюты.
    ///
    /// # Errors
    /// Ошибка чтения снимка или переполнение суммы.
    pub fn report(&self) -> Result<Report> {
        report(&self.connection()?)
    }
}

fn database() -> Result<Connection> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(
        "SET autoinstall_known_extensions = false; SET autoload_known_extensions = false;",
    )?;
    Ok(db)
}

fn totals<G: From<String>>(db: &Connection, sql: &str) -> Result<Vec<Total<G>>> {
    let mut query = db.prepare(sql)?;
    let mut rows = query.query([])?;
    let mut totals = Vec::new();
    while let Some(row) = rows.next()? {
        totals.push(Total {
            currency: row.get::<_, String>(0)?.into(),
            group: row.get::<_, Option<String>>(1)?.map(G::from),
            spent: decimal::from_sql(&row.get::<_, String>(2)?)?,
        });
    }
    Ok(totals)
}

fn report(db: &Connection) -> Result<Report> {
    let (operations, receipts) = db.query_row(
        "SELECT (SELECT count(*) FROM operations), count(operation_id) FROM receipts",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(Report {
        operations,
        movements: db.query_row("SELECT count(*) FROM movements", [], |row| row.get(0))?,
        receipts,
        total_receipts: db.query_row("SELECT count(*) FROM receipts", [], |row| row.get(0))?,
        unreconciled: db.query_row(
            "SELECT count(*) FROM purchases WHERE source='unreconciled'",
            [],
            |row| row.get(0),
        )?,
        by_mcc: totals(
            db,
            "SELECT currency, mcc, sum(amount)::VARCHAR FROM purchase_debits GROUP BY ALL ORDER BY ALL",
        )?,
        by_category: totals(
            db,
            "SELECT currency, category, sum(amount)::VARCHAR FROM purchase_debits GROUP BY ALL ORDER BY ALL",
        )?,
        by_class: totals(
            db,
            "SELECT currency, purchase_class, sum(amount)::VARCHAR FROM purchases GROUP BY ALL ORDER BY ALL",
        )?,
    })
}
