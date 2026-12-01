use axum::{Router, response::Html, routing::get};
use belladonna::application::{FirefoxAuthenticator, FnsAuthenticator};
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "requires the bundled Firefox and a display"]
async fn firefox_fills_the_phone_and_reads_the_completed_session() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route("/login", get(|| async {
        Html(r#"<input type="tel" aria-label="Телефон">
        <script>
        document.querySelector("input").addEventListener("input", (event) => {
            if (event.target.value === "+79000000001" && !localStorage.getItem("sourceDeviceId")) {
                localStorage.setItem("sourceDeviceId", "browser-fixture");
                sessionStorage.setItem("auth.token", "header.eyJzdWIiOnsiaWQiOiJmaXh0dXJlLWFjY291bnQifX0.signature");
            }
        });
        </script>"#)
    }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let browser = FirefoxAuthenticator::new(&origin).unwrap();
    let result = browser
        .sign_in("79000000001", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(result.account_id(), "fixture-account");
    let next = browser
        .sign_in("79000000001", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(next.account_id(), "fixture-account");
    server.abort();
}

#[tokio::test]
#[ignore = "requires the bundled Firefox and a display"]
async fn cancelling_an_open_login_closes_firefox_and_returns_interrupted() {
    use axum::extract::State;
    use std::sync::Arc;
    use tokio::sync::Notify;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let filled = Arc::new(Notify::new());
    let app = Router::new()
        .route(
            "/login",
            get(|| async {
                Html(
                    r#"<input type="tel"><script>
            document.querySelector("input").addEventListener("input", () => fetch("/filled"));
            </script>"#,
                )
            }),
        )
        .route(
            "/filled",
            get(|State(filled): State<Arc<Notify>>| async move {
                filled.notify_one();
            }),
        )
        .with_state(filled.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let browser = FirefoxAuthenticator::new(&origin).unwrap();
    let cancel = CancellationToken::new();
    let request = browser.sign_in("79000000001", &cancel);
    let cancel_login = async {
        tokio::time::timeout(std::time::Duration::from_secs(30), filled.notified())
            .await
            .unwrap();
        cancel.cancel();
    };
    let (result, ()) = tokio::join!(request, cancel_login);
    assert!(matches!(result, Err(belladonna::Error::Cancelled)));
    server.abort();
}
