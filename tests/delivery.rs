use belladonna::application::{
    Application, Reconciliation, WriteAttempt, WriteContext, WriteDriver,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Receiver {
    applied: Mutex<BTreeMap<String, Value>>,
    attempts: Mutex<Vec<(String, Value)>>,
}

#[async_trait::async_trait]
impl WriteDriver for Receiver {
    fn prepare(&self, _: &Value) -> Vec<Value> {
        vec![json!({"receipt": 1}), json!({"expense": 2})]
    }

    async fn write(&self, context: &WriteContext, request: &Value) -> WriteAttempt {
        self.attempts
            .lock()
            .unwrap()
            .push((context.operation_key.clone(), request.clone()));
        self.applied
            .lock()
            .unwrap()
            .insert(context.operation_key.clone(), request.clone());
        if request.get("expense").is_some() {
            WriteAttempt::Unknown
        } else {
            WriteAttempt::Confirmed(json!({"id": "external-receipt"}))
        }
    }

    async fn reconcile(&self, context: &WriteContext, request: &Value) -> Reconciliation {
        let objects = self.applied.lock().unwrap();
        assert_eq!(objects.get(&context.operation_key), Some(request));
        Reconciliation::Confirmed(json!({"id": "external-expense"}))
    }
}

#[tokio::test]
async fn a_lost_acknowledgement_resumes_the_saved_plan_without_writing_duplicates() {
    let directory = tempfile::tempdir().unwrap();
    let receiver = Arc::new(Receiver::default());
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_json_writer(receiver.clone());
    let destination = app
        .add_json("Тест", &directory.path().join("export.json"))
        .await
        .unwrap();
    app.set_selected_connections(&[destination]).await.unwrap();
    let first = app.sync_run().await.unwrap();
    assert_eq!(first.state, "partial");
    drop(app);

    let app = Application::open(directory.path(), false)
        .await
        .unwrap()
        .with_json_writer(receiver.clone());
    let next = app.sync_run().await.unwrap();
    assert_eq!(next.state, "succeeded");
    assert_eq!(receiver.applied.lock().unwrap().len(), 2);
    assert_eq!(receiver.attempts.lock().unwrap().len(), 2);
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    assert_eq!(receiver.attempts.lock().unwrap().len(), 2);
}

struct Unverifiable(std::sync::atomic::AtomicUsize);

#[async_trait::async_trait]
impl WriteDriver for Unverifiable {
    async fn write(&self, _: &WriteContext, _: &Value) -> WriteAttempt {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        WriteAttempt::Unknown
    }
}

#[tokio::test]
async fn an_unknown_write_remains_pending_when_the_driver_cannot_reconcile() {
    let directory = tempfile::tempdir().unwrap();
    let writer = Arc::new(Unverifiable(std::sync::atomic::AtomicUsize::new(0)));
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_json_writer(writer.clone());
    let id = app
        .add_json("Тест", &directory.path().join("export.json"))
        .await
        .unwrap();
    app.set_selected_connections(&[id]).await.unwrap();
    for _ in 0..2 {
        let run = app.sync_run().await.unwrap();
        assert_eq!(run.state, "failed");
        assert_eq!(
            run.connections[0].error.as_ref().unwrap()["code"],
            "delivery_unknown"
        );
    }
    assert_eq!(writer.0.load(std::sync::atomic::Ordering::SeqCst), 1);
}

struct RevisionReceiver(Mutex<Vec<(i64, Value)>>);

#[async_trait::async_trait]
impl WriteDriver for RevisionReceiver {
    fn prepare(&self, _: &Value) -> Vec<Value> {
        vec![json!({"part": 1}), json!({"part": 2})]
    }

    async fn write(&self, context: &WriteContext, request: &Value) -> WriteAttempt {
        self.0
            .lock()
            .unwrap()
            .push((context.config_revision, request.clone()));
        if context.config_revision == 1 && request["part"] == 2 {
            WriteAttempt::Rejected
        } else {
            WriteAttempt::Confirmed(json!({"part": request["part"]}))
        }
    }
}

#[tokio::test]
async fn an_explicitly_rejected_plan_can_be_replaced_after_a_revision_change() {
    let directory = tempfile::tempdir().unwrap();
    let writer = Arc::new(RevisionReceiver(Mutex::new(Vec::new())));
    let app = Application::open(directory.path(), true)
        .await
        .unwrap()
        .with_json_writer(writer.clone());
    let id = app
        .add_json("Тест", &directory.path().join("export.json"))
        .await
        .unwrap();
    app.set_selected_connections(std::slice::from_ref(&id))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "partial");

    app.rename_connection(&id, "Другая настройка", 1)
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
    let attempts = writer.0.lock().unwrap();
    assert_eq!(
        attempts
            .iter()
            .map(|(revision, _)| *revision)
            .collect::<Vec<_>>(),
        [1, 1, 2, 2]
    );
}

#[derive(Default)]
struct CrashReceiver {
    applied: Mutex<BTreeMap<String, Value>>,
    observed: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl WriteDriver for CrashReceiver {
    async fn write(&self, context: &WriteContext, request: &Value) -> WriteAttempt {
        self.applied
            .lock()
            .unwrap()
            .insert(context.operation_key.clone(), request.clone());
        self.observed.notify_one();
        std::future::pending().await
    }

    async fn reconcile(&self, context: &WriteContext, request: &Value) -> Reconciliation {
        let objects = self.applied.lock().unwrap();
        assert_eq!(objects.get(&context.operation_key), Some(request));
        Reconciliation::Confirmed(Value::Null)
    }
}

#[test]
fn an_in_flight_operation_survives_abrupt_coordinator_shutdown() {
    let directory = tempfile::tempdir().unwrap();
    let writer = Arc::new(CrashReceiver::default());
    let first_runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let id = first_runtime.block_on(async {
        let app = Application::open(directory.path(), true)
            .await
            .unwrap()
            .with_json_writer(writer.clone());
        let target = app
            .add_json("Тест", &directory.path().join("export.json"))
            .await
            .unwrap();
        app.set_selected_connections(&[target]).await.unwrap();
        let id = app.start_sync().await.unwrap();
        writer.observed.notified().await;
        id
    });
    drop(first_runtime);

    let second_runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    second_runtime.block_on(async {
        let app = Application::open(directory.path(), false)
            .await
            .unwrap()
            .with_json_writer(writer.clone());
        assert_eq!(app.sync_run().await.unwrap().state, "succeeded");
        let previous = app.get_sync_status(Some(&id)).await.unwrap().unwrap();
        assert_eq!(previous.state, "interrupted");
        assert_eq!(writer.applied.lock().unwrap().len(), 1);
    });
}
