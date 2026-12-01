#[tokio::main]
async fn main() -> playwright_rs::Result<()> {
    playwright_rs::install_browsers(Some(&["firefox"])).await
}
