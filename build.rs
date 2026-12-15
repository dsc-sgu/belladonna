use std::path::PathBuf;
use std::process::Command;

fn main() {
    duckdb_rpath();
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_none() {
        return;
    }
    println!("cargo:rerun-if-changed=qml");
    println!("cargo:rerun-if-env-changed=QMAKE");
    let output = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
    let binary = format!("rcc{}", std::env::consts::EXE_SUFFIX);
    let rcc = ["QT_HOST_LIBEXECS", "QT_HOST_BINS"]
        .into_iter()
        .map(|variable| query_qt(variable).join(&binary))
        .find(|path| path.is_file())
        .expect("Qt resource compiler rcc");
    let status = Command::new(rcc)
        .args(["--binary", "qml/belladona.qrc", "-o"])
        .arg(output.join("belladonna.rcc"))
        .status()
        .expect("run Qt resource compiler");
    assert!(status.success(), "Qt resource compilation failed");

    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icons/coin_purse.ico");
        println!("cargo:rerun-if-changed=src/qt/window_icon.rc");
        embed_resource::compile_for(
            "src/qt/window_icon.rc",
            &["belladonna-gui"],
            embed_resource::NONE,
        )
        .manifest_optional()
        .expect("Windows application icon");
    }
}

fn query_qt(variable: &str) -> PathBuf {
    let qmake = std::env::var_os("QMAKE").unwrap_or_else(|| "qmake".into());
    let result = Command::new(qmake)
        .args(["-query", variable])
        .output()
        .expect("find Qt through qmake");
    assert!(result.status.success(), "qmake could not query {variable}");
    PathBuf::from(
        String::from_utf8(result.stdout)
            .expect("Qt path must be UTF-8")
            .trim(),
    )
}

// Cargo задаёт путь загрузчика только для cargo run/test. При прямом запуске
// ищем библиотеку рядом с программой или в общем для профилей кеше DuckDB.
fn duckdb_rpath() {
    let origin = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => "@loader_path",
        Ok("linux") => "$ORIGIN",
        _ => return,
    };
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{origin}");
    let Some(dir) = std::env::var_os("DEP_DUCKDB_INCLUDE").map(PathBuf::from) else {
        return;
    };
    if let Some(cache) = dir.ancestors().find(|p| p.ends_with("duckdb-download"))
        && let Some(root) = cache.parent()
        && let Ok(relative) = dir.strip_prefix(root)
    {
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-rpath,{origin}/../{}",
            relative.display()
        );
    }
}
