//! Локальный снимок банковских операций и аналитика без постоянной БД.
mod input;
mod model;

use duckdb::Connection;
use serde::Serialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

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
pub struct Total {
    pub currency: String,
    pub group: Option<String>,
    pub spent_minor: i64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub movements: i64,
    pub receipts: i64,
    pub unreconciled: i64,
    pub by_mcc: Vec<Total>,
    pub by_category: Vec<Total>,
    pub by_class: Vec<Total>,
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
        for dir in ["raw/tbank", "raw/ozon", "raw/fns", "data"] {
            fs::create_dir_all(self.root.join(dir))?;
        }
        match fs::File::create_new(self.root.join("rules.toml")) {
            Ok(mut file) => file.write_all(include_bytes!("rules.toml"))?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.root.join("data/operations.parquet")
    }

    /// Собирает все выписки заново под блокировкой одного писателя.
    /// Старый снимок заменяется только после проверки нового файла.
    ///
    /// # Errors
    /// Нет движений, конфликт исходных данных, занят каталог или ошибка ввода-вывода.
    pub fn rebuild(&self) -> Result<Report> {
        self.init()?;
        let data = self.root.join("data");
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data.join("import.lock"))?;
        fs2::FileExt::try_lock_exclusive(&lock)?;
        let rows = input::load(&self.root)?;
        let file = tempfile::NamedTempFile::new_in(data)?;
        let db = database()?;
        db.execute(
            include_str!("write.sql"),
            [
                serde_json::to_string(&rows)?.as_str(),
                filename(file.path())?,
            ],
        )?;
        let report = report(&open(file.path())?)?;
        if usize::try_from(report.movements).ok() != Some(rows.len()) {
            return Err(Error::Invalid("Не все операции записаны в Parquet"));
        }
        file.as_file().sync_all()?;
        file.persist(self.path()).map_err(|e| e.error)?;
        Ok(report)
    }

    /// Возвращает локальный сеанс с представлениями `movements` и `purchases`.
    ///
    /// # Errors
    /// Снимок отсутствует или не читается.
    pub fn connection(&self) -> Result<Connection> {
        open(&self.path())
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

fn filename(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|name| !name.contains(['*', '?', '[']))
        .ok_or(Error::Invalid(
            "Для Parquet нужен путь UTF-8 без шаблонов поиска",
        ))
}

fn open(path: &Path) -> Result<Connection> {
    let db = database()?;
    db.execute("SET VARIABLE snapshot = ?", [filename(path)?])?;
    db.execute_batch(include_str!("views.sql"))?;
    Ok(db)
}

fn report(db: &Connection) -> Result<Report> {
    let totals = |sql: &str| -> Result<Vec<Total>> {
        Ok(db
            .prepare(sql)?
            .query_map([], |row| {
                Ok(Total {
                    currency: row.get(0)?,
                    group: row.get(1)?,
                    spent_minor: row.get(2)?,
                })
            })?
            .collect::<duckdb::Result<_>>()?)
    };
    let (movements, receipts) = db.query_row(
        "SELECT count(*), count(receipt) FROM movements",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(Report {
        movements,
        receipts,
        unreconciled: db.query_row(
            "SELECT count(*) FROM purchases WHERE source='unreconciled'",
            [],
            |row| row.get(0),
        )?,
        by_mcc: totals(
            "SELECT currency, mcc, sum(-amount_minor)::BIGINT FROM movements WHERE kind='purchase' GROUP BY ALL ORDER BY ALL",
        )?,
        by_category: totals(
            "SELECT currency, category, sum(-amount_minor)::BIGINT FROM movements WHERE kind='purchase' GROUP BY ALL ORDER BY ALL",
        )?,
        by_class: totals(
            "SELECT currency, purchase_class, sum(amount_minor)::BIGINT FROM purchases GROUP BY ALL ORDER BY ALL",
        )?,
    })
}
