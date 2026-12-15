use super::model::{Operation, Receipts, Rules};
use super::{Error, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn files(dir: &Path, extension: &str) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(extension))
            && entry.file_type()?.is_file()
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

pub(super) fn load(root: &Path) -> Result<Vec<Operation>> {
    let rules: Rules = toml::from_str(&fs::read_to_string(root.join("rules.toml"))?)?;
    let tbank_dir = root.join("raw/tbank");
    let ofx = files(&tbank_dir, "ofx")?
        .iter()
        .map(tbank::ofx::parse)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let csv = files(&tbank_dir, "csv")?
        .iter()
        .map(tbank::csv::parse)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let pdf = files(&tbank_dir, "pdf")?
        .iter()
        .map(tbank::pdf::parse)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut tbank = tbank::Builder::new();
    for report in &ofx {
        tbank = tbank.ofx(report)?;
    }
    for report in &csv {
        if !report.unparsed.is_empty() {
            return Err(Error::Invalid("В CSV Т-Банка есть неразобранные строки"));
        }
        tbank = tbank.csv(report);
    }
    for report in &pdf {
        if !report.is_complete() {
            return Err(Error::Invalid("Неполная выписка PDF Т-Банка"));
        }
        tbank = tbank.pdf(report);
    }
    let statements = files(&root.join("raw/ozon"), "pdf")?
        .iter()
        .map(ozon::pdf::parse)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut ozon = ozon::Builder::new();
    for report in &statements {
        ozon = ozon.pdf(report)?;
    }
    let mut rows = tbank
        .build()
        .into_iter()
        .chain(ozon.build())
        .map(|row| Operation::new(row, &rules))
        .collect::<Result<Vec<_>>>()?;
    if rows.is_empty() {
        return Err(Error::Invalid(
            "Нет движений: добавьте OFX Т-Банка или PDF Ozon Банка в raw",
        ));
    }
    let mut receipts = Receipts::default();
    for path in files(&root.join("raw/fns"), "json")? {
        let archive = fns::Archive::parse(&fs::read_to_string(path)?)?;
        for receipt in archive.receipts() {
            receipts.add(receipt?, &rules)?;
        }
    }
    receipts.attach(&mut rows);
    Ok(rows)
}
