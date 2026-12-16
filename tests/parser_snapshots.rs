//! Контракты публичных парсеров. Входные файлы и эталоны только синтетические.
use insta::assert_debug_snapshot;
use std::{fs, path::Path};

const FIXTURES: &str = "tests/fixtures/parsers";
const TBANK: &str = "crates/tbank/tests/fixtures";

#[test]
fn tbank_reports_and_merged_operations() {
    let source = Path::new(TBANK);
    let files = Path::new(FIXTURES);
    let ofx = tbank::ofx::parse(source.join("operations.ofx")).unwrap();
    let csv = tbank::csv::parse(source.join("operations.csv")).unwrap();
    let details = tbank::csv::parse(files.join("details.csv")).unwrap();
    let movement = tbank::pdf::parse(files.join("tbank-movement.pdf")).unwrap();
    let credit = tbank::pdf::parse(files.join("tbank-credit.pdf")).unwrap();
    assert!(movement.is_complete() && credit.is_complete());
    let rows = tbank::Builder::new()
        .ofx(&ofx)
        .unwrap()
        .csv(&details)
        .pdf(&movement)
        .pdf(&credit)
        .build();
    assert_debug_snapshot!("tbank_ofx", ofx);
    assert_debug_snapshot!("tbank_csv", csv);
    assert_debug_snapshot!("tbank_csv_details", details);
    assert_debug_snapshot!("tbank_movement", movement);
    assert_debug_snapshot!("tbank_credit", credit);
    assert_debug_snapshot!("tbank_builder", rows);
}

#[test]
fn ozon_reports_and_merged_operations() {
    let files = Path::new(FIXTURES);
    let classic = ozon::pdf::parse(files.join("ozon-classic.pdf")).unwrap();
    let extended = ozon::pdf::parse(files.join("ozon-extended.pdf")).unwrap();
    let closures = ozon::pdf::parse_closures(files.join("ozon-closures.pdf")).unwrap();
    let rows = ozon::Builder::new()
        .pdf(&classic)
        .unwrap()
        .pdf(&extended)
        .unwrap()
        .build();
    assert_debug_snapshot!("ozon_classic", classic);
    assert_debug_snapshot!("ozon_extended", extended);
    assert_debug_snapshot!("ozon_closures", closures);
    assert_debug_snapshot!("ozon_builder", rows);
}

#[test]
fn pdf_pages_keep_columns_and_page_breaks() {
    let path = Path::new(FIXTURES).join("ozon-classic.pdf");
    let pages = statement_pdf::read_pages(&path).unwrap();
    assert_debug_snapshot!("statement_pages", pages);
    assert_eq!(statement_pdf::read_text(&path).unwrap(), pages.concat());
}

#[test]
fn fiscal_documents() {
    let receipts = fns::parse(include_str!("fixtures/parsers/receipts.json")).unwrap();
    assert_debug_snapshot!("fns", receipts);
}

#[test]
fn portfolio_json() {
    let portfolio: belladonna::finance::Portfolio =
        serde_json::from_str(include_str!("fixtures/portfolio.json")).unwrap();
    assert_debug_snapshot!("portfolio", portfolio);
}

#[test]
fn categories_after_import() {
    let dir = tempfile::tempdir().unwrap();
    let store = belladonna::Store::new(dir.path());
    store.init().unwrap();
    let raw = dir.path().join("raw");
    fs::copy(
        Path::new(TBANK).join("operations.ofx"),
        raw.join("tbank/operations.ofx"),
    )
    .unwrap();
    for (name, bank) in [
        ("details.csv", "tbank"),
        ("tbank-movement.pdf", "tbank"),
        ("tbank-credit.pdf", "tbank"),
        ("ozon-classic.pdf", "ozon"),
        ("ozon-extended.pdf", "ozon"),
        ("receipts.json", "fns"),
    ] {
        fs::copy(Path::new(FIXTURES).join(name), raw.join(bank).join(name)).unwrap();
    }
    fs::write(
        dir.path().join("rules.toml"),
        "[mcc]\n'5812' = 'Рестораны'\n[purchases]\n'Чай' = 'Напитки'\n",
    )
    .unwrap();
    let report = store.rebuild().unwrap();
    assert_debug_snapshot!("import_report", report);
}
