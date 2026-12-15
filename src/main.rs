#[cfg(feature = "legacy-sqlite")]
#[path = "cli/legacy.rs"]
mod interface;
#[cfg(not(feature = "legacy-sqlite"))]
#[path = "cli/parquet.rs"]
mod interface;

fn main() -> std::process::ExitCode {
    interface::main()
}
