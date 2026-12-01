use belladona::application::{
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
