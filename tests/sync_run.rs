use belladonna::application::{Application, WriteAttempt, WriteContext, WriteDriver};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::Notify;

#[derive(Default)]
struct PausedWriter {
    entered: Notify,
    release: Notify,
}

#[async_trait::async_trait]
impl WriteDriver for PausedWriter {
    async fn write(&self, _: &WriteContext, _: &Value) -> WriteAttempt {
        self.entered.notify_one();
        self.release.notified().await;
        WriteAttempt::Confirmed(json!({"saved": true}))
    }
}

#[tokio::test]
async fn provider_list_contains_anytype_only_when_enabled() {
    let directory = tempfile::tempdir().unwrap();
    let app = Application::open(directory.path(), true).await.unwrap();
    let keys: Vec<_> = app
        .list_providers()
        .into_iter()
        .map(|row| row.key)
        .collect();
    let expected: &[&str] = if cfg!(feature = "anytype") {
        &["fns", "anytype", "ofx", "json"]
    } else {
        &["fns", "ofx", "json"]
    };
    assert_eq!(keys.as_slice(), expected);
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn a_second_process_observes_the_active_run_and_gets_a_busy_exit_code() {
    let directory = tempfile::tempdir().unwrap();
    let writer = Arc::new(PausedWriter::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_json_writer(writer.clone());
    let id = app
        .add_json("Тест", &directory.path().join("export.json"))
        .await
        .unwrap();
    app.set_selected_connections(&[id]).await.unwrap();

    let active = app.sync_run();
    let competing = async {
        writer.entered.notified().await;
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_belladonna"))
            .arg("--data-dir")
            .arg(directory.path())
            .args(["--format", "json", "sync", "run"])
            .output()
            .unwrap();
        writer.release.notify_one();
        output
    };
    let (active, competing) = tokio::join!(active, competing);
    assert_eq!(competing.status.code(), Some(4));
    let response: Value = serde_json::from_slice(&competing.stdout).unwrap();
    assert_eq!(
        response["error"]["details"]["run_id"],
        active.unwrap().run_id
    );
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
}

#[tokio::test]
async fn cancellation_during_write_saves_the_acknowledgement_and_interrupts_the_run() {
    let directory = tempfile::tempdir().unwrap();
    let writer = Arc::new(PausedWriter::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_json_writer(writer.clone());
    let id = app
        .add_json("Тест", &directory.path().join("export.json"))
        .await
        .unwrap();
    app.set_selected_connections(&[id]).await.unwrap();

    let run = app.start_sync().await.unwrap();
    writer.entered.notified().await;
    assert_eq!(
        app.get_sync_status(Some(&run))
            .await
            .unwrap()
            .unwrap()
            .state,
        "running"
    );
    app.cancel_sync(&run).await.unwrap();
    writer.release.notify_one();
    let interrupted = app.wait_for_sync(&run).await.unwrap();
    assert_eq!(interrupted.state, "interrupted");
    assert_eq!(
        interrupted.connections[0].write_status.as_deref(),
        Some("succeeded")
    );

    let next = tokio::time::timeout(std::time::Duration::from_secs(2), app.sync_run())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.state, "succeeded");
}
