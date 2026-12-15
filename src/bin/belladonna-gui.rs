#[cfg(feature = "legacy-sqlite")]
#[path = "desktop/legacy.rs"]
mod interface;
#[cfg(not(feature = "legacy-sqlite"))]
#[path = "desktop/parquet.rs"]
mod interface;

fn main() -> std::process::ExitCode {
    interface::main()
}
