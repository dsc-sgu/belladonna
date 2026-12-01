use belladonna::Result;
use belladonna::application::{Application, FnsAuthenticator, FnsPage, FnsReader, FnsSession};
use rstest::rstest;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

mod common;
use common::MemorySecrets;

#[derive(Default)]
struct FnsStand {
    accounts: Mutex<BTreeMap<String, String>>,
    opened: Mutex<Vec<String>>,
    read: Mutex<Vec<String>>,
    expired: Mutex<bool>,
}

#[async_trait::async_trait]
impl FnsAuthenticator for FnsStand {
    async fn sign_in(&self, phone: &str, _: &CancellationToken) -> Result<FnsSession> {
        self.opened.lock().unwrap().push(phone.to_owned());
        let accounts = self.accounts.lock().unwrap();
        Ok(FnsSession::new(
            accounts[phone].clone(),
            "fixture-authorization".to_owned(),
        ))
    }
}

#[async_trait::async_trait]
impl FnsReader for FnsStand {
    async fn list_page(
        &self,
        session: &mut FnsSession,
        offset: usize,
        _: Option<chrono::NaiveDate>,
    ) -> Result<FnsPage> {
        assert_eq!(offset, 0);
        if std::mem::take(&mut *self.expired.lock().unwrap()) {
            return Err(belladonna::Error::FnsSessionExpired);
        }
        self.read
            .lock()
            .unwrap()
            .push(session.account_id().to_owned());
        Ok(FnsPage::empty())
    }
}

#[rstest]
#[case::confirmed("first", "succeeded", &["first"])]
#[case::different_account("second", "failed", &[])]
#[tokio::test]
async fn the_confirmed_account_is_checked_before_reading(
    #[case] login: &str,
    #[case] state: &str,
    #[case] reads: &[&str],
) {
    let dir = tempfile::tempdir().unwrap();
    let fns = Arc::new(FnsStand::default());
    fns.accounts
        .lock()
        .unwrap()
        .insert("79000000001".to_owned(), "first".to_owned());
    let app = Application::open(dir.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()))
        .with_fns(fns.clone(), fns.clone());
    let first = app
        .add_live_fns("Первый", "+7 900 000 00 01")
        .await
        .unwrap();
    let second = app
        .add_live_fns("Второй", "+7 900 000 00 02")
        .await
        .unwrap();
    app.set_selected_connections(std::slice::from_ref(&first))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    fns.opened.lock().unwrap().clear();
    fns.read.lock().unwrap().clear();
    *fns.expired.lock().unwrap() = true;
    fns.accounts
        .lock()
        .unwrap()
        .insert("79000000001".to_owned(), login.to_owned());
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, state);
    assert_eq!(*fns.opened.lock().unwrap(), ["79000000001"]);
    assert_eq!(*fns.read.lock().unwrap(), reads);
    assert!(
        !run.connections
            .iter()
            .any(|entry| entry.connection_id == second)
    );
}

#[tokio::test]
async fn a_new_connection_for_a_known_account_recommends_the_existing_one() {
    let dir = tempfile::tempdir().unwrap();
    let fns = Arc::new(FnsStand::default());
    fns.accounts.lock().unwrap().extend([
        ("79000000001".to_owned(), "first-account".to_owned()),
        ("79000000002".to_owned(), "first-account".to_owned()),
        ("79000000003".to_owned(), "other-account".to_owned()),
    ]);
    let app = Application::open(dir.path(), true)
        .await
        .unwrap()
        .with_secret_store(Arc::new(MemorySecrets::default()))
        .with_fns(fns.clone(), fns.clone());
    let first = app.add_live_fns("Первый", "9000000001").await.unwrap();
    let duplicate = app.add_live_fns("Повтор", "9000000002").await.unwrap();
    let independent = app.add_live_fns("Другой", "9000000003").await.unwrap();
    app.set_selected_connections(std::slice::from_ref(&first))
        .await
        .unwrap();
    assert_eq!(app.sync_run().await.unwrap().state, "succeeded");

    fns.read.lock().unwrap().clear();
    app.set_selected_connections(&[duplicate.clone(), independent])
        .await
        .unwrap();
    let run = app.sync_run().await.unwrap();
    assert_eq!(run.state, "partial");
    let conflict = run
        .connections
        .iter()
        .find(|row| row.connection_id == duplicate)
        .unwrap();
    assert_eq!(
        conflict.error.as_ref().unwrap()["details"]["connection_id"],
        first
    );
    assert_eq!(*fns.read.lock().unwrap(), ["other-account"]);
}
