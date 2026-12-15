#[path = "desktop/advances.rs"]
mod advances;
#[path = "desktop/bank_accounting.rs"]
mod bank_accounting;
#[path = "desktop/bank_workflow.rs"]
mod bank_workflow;
#[path = "desktop/economy.rs"]
mod economy;
#[path = "desktop/ledger.rs"]
mod ledger;
#[path = "desktop/manual_transactions.rs"]
mod manual_transactions;
#[path = "desktop/models.rs"]
mod models;
#[path = "desktop/payment_funding.rs"]
mod payment_funding;
#[path = "desktop/purchase_review.rs"]
mod purchase_review;

use belladonna::application::{Application, RunStatus, system_timezone};
use belladonna::{Error, Result};
use clap::Parser;
use qtbridge::{QApp, QmlObject, qobject};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use tokio::runtime::{Handle, Runtime};

#[derive(Parser)]
struct Arguments {
    #[arg(long)]
    data_dir: Option<PathBuf>,
}

struct DesktopContext {
    application: Application,
    runtime: Handle,
    activation: PathBuf,
    connections: Rc<RefCell<models::ConnectionsModel>>,
    expenses: Rc<RefCell<models::ExpensesModel>>,
}

#[derive(Default)]
pub struct Desktop {
    context: Option<DesktopContext>,
    snapshot: Value,
    busy: bool,
    notice: String,
}

#[qobject]
impl Desktop {
    qproperty!("snapshot", Member = snapshot, Notify = snapshot_changed);
    qproperty!("busy", Member = busy, Notify = busy_changed);
    qproperty!("notice", Member = notice, Notify = notice_changed);

    #[qsignal]
    fn snapshot_changed(&mut self);

    #[qsignal]
    fn busy_changed(&mut self);

    #[qsignal]
    fn notice_changed(&mut self);

    #[qsignal]
    fn reply(&mut self, request: String, data: Value, error: String);

    #[qslot]
    fn take_activation(&self) -> bool {
        self.context
            .as_ref()
            .is_some_and(|context| std::fs::remove_file(&context.activation).is_ok())
    }

    #[qslot]
    fn refresh(&self) {
        let handle = self.get_thread_handle();
        let Some(context) = &self.context else { return };
        let app = context.application.clone();
        context.runtime.spawn(async move {
            let result = snapshot(&app).await;
            handle.invoke_mut(move |desktop| desktop.apply_snapshot(result));
        });
    }

    #[qslot]
    fn select_connections(&self, ids: Value) {
        self.command(String::new(), "select".into(), ids);
    }

    #[qslot]
    fn start_sync(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.busy_changed();
        let handle = self.get_thread_handle();
        let Some(context) = &self.context else { return };
        let app = context.application.clone();
        context.runtime.spawn(async move {
            let id = match app.start_sync().await {
                Ok(id) => id,
                Err(error) => {
                    handle.invoke_mut(move |desktop| desktop.apply_snapshot(Err(error)));
                    return;
                }
            };
            if let Some(mut updates) = app.subscribe_sync(&id) {
                loop {
                    let status = updates.borrow_and_update().clone();
                    let finished = status.phase == "finished";
                    let status = serde_json::to_value(status).unwrap_or(Value::Null);
                    handle.invoke_mut(move |desktop| desktop.apply_run(status, !finished));
                    if finished || updates.changed().await.is_err() {
                        break;
                    }
                }
            }
            let result = snapshot(&app).await;
            handle.invoke_mut(move |desktop| desktop.apply_snapshot(result));
        });
    }

    #[qslot]
    fn cancel_sync(&self) {
        self.command(
            String::new(),
            "cancel".into(),
            self.snapshot["run"]["run_id"].clone(),
        );
    }

    #[qslot]
    fn command(&self, request: String, action: String, arguments: Value) {
        let Some(context) = &self.context else { return };
        let app = context.application.clone();
        let handle = self.get_thread_handle();
        context.runtime.spawn(async move {
            let result = perform(&app, &action, &arguments).await;
            let editing_connection = arguments["id"].is_string();
            let refresh_after = matches!(
                action.as_str(),
                "select"
                    | "save_schedule"
                    | "toggle_schedule"
                    | "remove"
                    | "save_connection"
                    | "confirm_match"
                    | "assign_owner"
            );
            let updated = if refresh_after && result.is_ok() {
                Some(snapshot(&app).await)
            } else {
                None
            };
            handle.invoke_mut(move |desktop| {
                let (data, error) = match result {
                    Ok(value) => (value, String::new()),
                    Err(error) => (error.response()["details"].clone(), error.to_string()),
                };
                if action == "report"
                    && error.is_empty()
                    && let Some(context) = &desktop.context
                {
                    let expenses = data["expenses"].clone();
                    context
                        .expenses
                        .borrow()
                        .get_thread_handle()
                        .invoke_mut(move |model| model.replace(&expenses));
                }
                if action == "save_connection" && error.is_empty() {
                    desktop.notice = if editing_connection {
                        "Настройки подключения обновлены".into()
                    } else {
                        "Подключение добавлено".into()
                    };
                    desktop.notice_changed();
                }
                if request.is_empty() {
                    desktop.notice = error;
                    desktop.notice_changed();
                } else {
                    desktop.reply(request, data, error);
                }
                if let Some(result) = updated {
                    desktop.apply_snapshot(result);
                }
            });
        });
    }

    fn apply_snapshot(&mut self, result: Result<Value>) {
        match result {
            Ok(snapshot) => {
                self.busy = snapshot["run"]["state"] == "running";
                if snapshot != self.snapshot {
                    if let Some(context) = &self.context
                        && snapshot["connections"] != self.snapshot["connections"]
                        && let Ok(rows) = serde_json::from_value(snapshot["connections"].clone())
                    {
                        // Resetting a model can synchronously evaluate QML bindings on Desktop.
                        // Queue the reset so Qt can read Desktop after this borrow ends.
                        context
                            .connections
                            .borrow()
                            .get_thread_handle()
                            .invoke_mut(move |model| model.replace(rows));
                    }
                    self.snapshot = snapshot;
                    self.snapshot_changed();
                }
            }
            Err(error) => {
                self.busy = false;
                self.notice = error.to_string();
                self.notice_changed();
            }
        }
        self.busy_changed();
    }

    fn apply_run(&mut self, mut status: Value, busy: bool) {
        status["local"] = Value::Bool(busy);
        self.snapshot["run"] = status;
        self.busy = busy;
        self.snapshot_changed();
        self.busy_changed();
    }
}

async fn snapshot(app: &Application) -> Result<Value> {
    let run: Option<RunStatus> = app.get_sync_status(None).await?;
    let local = run
        .as_ref()
        .is_some_and(|run| app.subscribe_sync(&run.run_id).is_some());
    let mut run = serde_json::to_value(run)?;
    if run.is_object() {
        run["local"] = local.into();
    }
    Ok(json!({
        "providers": app.list_providers(),
        "connections": app.list_connections().await?,
        "run": run,
        "schedule": app.get_reminder_schedule().await?,
    }))
}

fn required<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or(Error::Invalid("Заполните обязательные поля"))
}

fn required_revision(input: &Value, key: &str) -> Result<i64> {
    input[key]
        .as_i64()
        .or_else(|| input[key].as_str().and_then(|value| value.parse().ok()))
        .ok_or(Error::Invalid("Обновите данные для подтверждения"))
}

async fn perform(app: &Application, action: &str, input: &Value) -> Result<Value> {
    match action {
        "select" => {
            let ids: Vec<String> = serde_json::from_value(input.clone())?;
            app.set_selected_connections(&ids).await?;
            Ok(Value::Null)
        }
        "cancel" => {
            let id = input.as_str().ok_or(Error::NotRunOwner)?;
            app.cancel_sync(id).await?;
            Ok(Value::Null)
        }
        "preview" => Ok(serde_json::to_value(Application::preview_schedule(
            required(input, "cron")?,
            chrono::Utc::now(),
            system_timezone()?,
            3,
        )?)?),
        "save_schedule" => Ok(serde_json::to_value(
            app.save_reminder_schedule(required(input, "cron")?).await?,
        )?),
        "toggle_schedule" => Ok(serde_json::to_value(
            app.set_reminders_enabled(input.as_bool().unwrap_or(false))
                .await?,
        )?),
        "remove" => {
            app.remove_connection(required(input, "id")?).await?;
            Ok(Value::Null)
        }
        "report" => Ok(serde_json::to_value(
            app.get_expense_report(input["from"].as_str(), input["to"].as_str())
                .await?,
        )?),
        "receipt" => Ok(serde_json::to_value(
            app.get_document(required(input, "id")?).await?,
        )?),
        #[cfg(feature = "anytype")]
        "anytype_delivery_details" => app.anytype_delivery_details(required(input, "id")?).await,
        #[cfg(feature = "anytype")]
        "anytype_authorize_retry" => {
            app.authorize_anytype_create_retry(required(input, "operation_key")?)
                .await?;
            Ok(Value::Null)
        }
        "matches" => Ok(serde_json::to_value(
            app.find_expense_matches(required(input, "id")?).await?,
        )?),
        "confirm_match" => {
            app.confirm_expense_match(required(input, "manual")?, required(input, "position")?)
                .await?;
            Ok(Value::Null)
        }
        #[cfg(feature = "anytype")]
        "owners" => Ok(serde_json::to_value(
            app.eligible_field_owners(required(input, "id")?, required(input, "field")?)
                .await?,
        )?),
        #[cfg(feature = "anytype")]
        "assign_owner" => {
            app.assign_field_owner(
                required(input, "id")?,
                required(input, "field")?,
                required(input, "connection")?,
            )
            .await?;
            Ok(Value::Null)
        }
        _ if action.starts_with("ledger_bank_") => bank_workflow::perform(app, action, input).await,
        _ if action.starts_with("ledger_manual_") => {
            manual_transactions::perform(app, action, input).await
        }
        _ if action.starts_with("ledger_") => ledger::perform(app, action, input).await,
        _ if action.starts_with("economy_advance_") => advances::perform(app, action, input).await,
        _ if action.starts_with("economy_purchase_") => {
            purchase_review::perform(app, action, input).await
        }
        _ if action.starts_with("economy_payment_") => {
            payment_funding::perform(app, action, input).await
        }
        _ if action.starts_with("economy_") => economy::perform(app, action, input).await,
        _ => connection_command(app, action, input).await,
    }
}

#[cfg(feature = "anytype")]
fn anytype_credential(input: &Value) -> belladonna::application::AnytypeCredential<'_> {
    use belladonna::application::AnytypeCredential;

    if let Some(token) = input["token"].as_str().filter(|token| !token.is_empty()) {
        AnytypeCredential::Input(token)
    } else {
        AnytypeCredential::Saved(input["id"].as_str().unwrap_or_default())
    }
}

async fn connection_command(app: &Application, action: &str, input: &Value) -> Result<Value> {
    match action {
        "settings" => {
            let settings = app.get_connection_settings(required(input, "id")?).await?;
            // QtBridge converts JSON numbers from QML to floats. Keep the revision exact.
            let revision = settings.config_revision.to_string();
            let mut data = serde_json::to_value(settings)?;
            data["config_revision"] = revision.into();
            Ok(data)
        }
        #[cfg(feature = "anytype")]
        "spaces" => Ok(serde_json::to_value(
            app.inspect_anytype(required(input, "base_url")?, anytype_credential(input))
                .await?,
        )?),
        #[cfg(feature = "anytype")]
        "types" => Ok(serde_json::to_value(
            app.list_anytype_types(
                required(input, "base_url")?,
                anytype_credential(input),
                required(input, "space_id")?,
            )
            .await?,
        )?),
        #[cfg(feature = "anytype")]
        "fields" => Ok(serde_json::to_value(
            app.list_anytype_fields(
                required(input, "base_url")?,
                anytype_credential(input),
                required(input, "space_id")?,
                required(input, "type")?,
            )
            .await?,
        )?),
        "save_connection" => save_connection(app, input).await,
        _ => Err(Error::Invalid("Неизвестная команда интерфейса")),
    }
}

async fn save_connection(app: &Application, input: &Value) -> Result<Value> {
    let provider = required(input, "provider")?;
    if !app
        .list_providers()
        .iter()
        .any(|entry| entry.key == provider)
    {
        return Err(Error::Invalid("Выберите провайдера"));
    }
    let name = required(input, "name")?;
    let connection = input["id"]
        .as_str()
        .map(|id| {
            let revision = input["expected_revision"]
                .as_str()
                .and_then(|value| value.parse::<i64>().ok())
                .filter(|revision| *revision > 0)
                .ok_or(Error::Invalid("Обновите настройки подключения"))?;
            Ok::<_, Error>((id, revision))
        })
        .transpose()?;
    #[cfg(feature = "anytype")]
    if provider == "anytype" {
        let mut draft = input.clone();
        draft["expected_revision"] = json!(connection.map(|(_, revision)| revision));
        let draft = serde_json::from_value(draft)?;
        return Ok(serde_json::to_value(
            app.save_anytype(&draft, anytype_credential(input)).await?,
        )?);
    }
    if provider == "fns"
        && let Some(token) = input["token"]
            .as_str()
            .filter(|token| !token.trim().is_empty())
    {
        return Ok(serde_json::to_value(
            app.save_fns_token(connection, name, required(input, "phone")?, token)
                .await?,
        )?);
    }
    if provider == "ofx" {
        use std::path::Path;
        let path = Path::new(required(input, "output")?);
        let csv = input["csv"]
            .as_str()
            .filter(|value| !value.trim().is_empty())
            .map(Path::new);
        return if let Some((id, revision)) = connection {
            let revision = app
                .edit_ofx_connection(id, name, path, csv, revision)
                .await?;
            Ok(json!({"connection_id":id, "config_revision":revision}))
        } else {
            Ok(json!({"connection_id":app.add_ofx_connection_with_csv(name, path, csv).await?}))
        };
    }
    if let Some((id, revision)) = connection {
        let revision = app
            .edit_local_connection(
                id,
                name,
                input["phone"].as_str(),
                input["output"].as_str(),
                revision,
            )
            .await?;
        return Ok(json!({"connection_id":id, "config_revision":revision}));
    }
    let id = match provider {
        "fns" => app.add_live_fns(name, required(input, "phone")?).await?,
        "json" => {
            app.add_json(name, required(input, "output")?.as_ref())
                .await?
        }
        "ofx" => {
            app.add_ofx_connection(name, required(input, "output")?.as_ref())
                .await?
        }
        _ => return Err(Error::Invalid("Выберите провайдера")),
    };
    Ok(json!({"connection_id":id}))
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn configure_bundled_browser() {
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    let Some(directory) = executable.parent() else {
        return;
    };
    let resources = if cfg!(target_os = "macos") {
        directory.join("../Resources")
    } else {
        directory.to_owned()
    };
    for (variable, name) in [
        ("PLAYWRIGHT_DRIVER_PATH", "playwright"),
        ("PLAYWRIGHT_BROWSERS_PATH", "browsers"),
    ] {
        let path = resources.join(name);
        if path.is_dir() && std::env::var_os(variable).is_none() {
            // SAFETY: this is called from main before Qt or Tokio starts any threads.
            unsafe { std::env::set_var(variable, path) };
        }
    }
}

fn main() -> std::process::ExitCode {
    // SAFETY: style selection only touches the environment before Qt and Tokio start.
    unsafe { belladona_select_kde_style() };
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    configure_bundled_browser();
    match run() {
        Ok(code) => std::process::ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<i32> {
    let args = Arguments::parse();
    let data = args
        .data_dir
        .or_else(belladonna::application::default_data_directory)
        .ok_or(Error::Invalid("Укажите каталог данных через --data-dir"))?;
    let data = std::path::absolute(data)?;
    std::fs::create_dir_all(&data)?;
    let activation = data.join("window.activate");
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("window.lock"))?;
    match fs2::FileExt::try_lock_exclusive(&lock) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
            std::fs::write(&activation, [])?;
            return Ok(0);
        }
        Err(error) => return Err(error.into()),
    }
    let runtime = Runtime::new()?;
    let application = runtime.block_on(Application::open(&data, true))?;
    let mut window = create_window(application, &runtime, activation)?;
    window.load_qml_from_file("qrc:/belladona/Main.qml");
    Ok(window.run())
}

fn create_window(application: Application, runtime: &Runtime, activation: PathBuf) -> Result<QApp> {
    let initial = runtime.block_on(snapshot(&application))?;
    let busy = initial["run"]["state"] == "running";
    let connections = Rc::new(RefCell::new(models::ConnectionsModel::default()));
    connections
        .borrow_mut()
        .replace(serde_json::from_value(initial["connections"].clone())?);
    let expenses = Rc::new(RefCell::new(models::ExpensesModel::default()));
    let backend = Rc::new(RefCell::new(Desktop {
        context: Some(DesktopContext {
            application,
            runtime: runtime.handle().clone(),
            activation,
            connections: connections.clone(),
            expenses: expenses.clone(),
        }),
        snapshot: initial,
        busy,
        notice: String::new(),
    }));

    let mut window = QApp::new();
    if !qtbridge::qresource::register_bytes(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/belladonna.rcc"
    ))) {
        return Err(Error::Invalid("Не удалось загрузить ресурсы Qt"));
    }
    // SAFETY: QApp initialized QGuiApplication on this thread and the icon is in the registered resource.
    unsafe { belladona_set_window_icon() };
    window
        .set_initial_object("desktop", backend)
        .set_initial_object("connectionsModel", connections)
        .set_initial_object("expensesModel", expenses);
    Ok(window)
}

unsafe extern "C" {
    fn belladona_set_window_icon();
    fn belladona_select_kde_style();
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[cfg(feature = "anytype")]
    use belladonna::application::{FirefoxAuthenticator, FnsHttpReader};
    #[cfg(any(feature = "anytype", feature = "cli"))]
    use qtbridge::qtbridge_type_lib::QString;

    #[cfg(not(feature = "anytype"))]
    #[tokio::test]
    async fn desktop_rejects_disabled_anytype_commands() {
        let directory = tempfile::tempdir().unwrap();
        let app = Application::open(directory.path(), true).await.unwrap();
        let input = json!({"provider": "anytype", "name": "Fixture"});
        assert!(matches!(
            perform(&app, "save_connection", &input).await,
            Err(Error::Invalid("Выберите провайдера"))
        ));
        for action in ["spaces", "types", "fields", "anytype_authorize_retry"] {
            assert!(matches!(
                perform(&app, action, &input).await,
                Err(Error::Invalid("Неизвестная команда интерфейса"))
            ));
        }
        assert!(app.list_connections().await.unwrap().is_empty());
    }

    #[cfg(feature = "anytype")]
    #[test]
    #[ignore = "requires the Qt Quick runtime and a Qt platform, such as offscreen"]
    fn saving_connections_renders_the_new_rows() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = Runtime::new().unwrap();
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
        let anytype_url = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = axum::Router::new()
                .route(
                    "/v2/spaces",
                    axum::routing::get(|| async {
                        axum::Json(json!({
                            "data": [{"id": "test-space", "name": "Test"}], "has_more": false
                        }))
                    }),
                )
                .route(
                    "/api/v1/receipt",
                    axum::routing::post(|| async { axum::http::StatusCode::UNPROCESSABLE_ENTITY }),
                );
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            format!("http://{address}")
        });
        let application = runtime
            .block_on(Application::open(directory.path(), true))
            .unwrap()
            .with_fns(
                std::sync::Arc::new(FirefoxAuthenticator::default()),
                std::sync::Arc::new(FnsHttpReader::new(&anytype_url).unwrap()),
            );
        let mut window = create_window(
            application.clone(),
            &runtime,
            directory.path().join("window.activate"),
        )
        .unwrap();
        window
            .set_initial_property("anytypeUrl", &QString::from(anytype_url))
            .load_qml(include_bytes!("../../tests/qml/save_connections.qml"));
        assert_eq!(window.run(), 0);
        let connections = runtime.block_on(application.list_connections()).unwrap();
        assert_eq!(connections.len(), 2);
        assert!(connections.iter().any(|row| row.provider_key == "fns"));
        assert!(connections.iter().any(|row| row.provider_key == "anytype"));
        let fns = connections
            .iter()
            .find(|row| row.provider_key == "fns")
            .unwrap();
        let settings = runtime
            .block_on(application.get_connection_settings(&fns.connection_id))
            .unwrap();
        assert_eq!(settings.config_revision, 2);
        assert!(settings.has_secret);
    }

    #[cfg(feature = "cli")]
    #[test]
    #[ignore = "requires Qt Quick, an offscreen platform and the built CLI binary"]
    fn cli_and_qt_share_evidence_and_detect_a_stale_settlement() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = Runtime::new().unwrap();
        let application = runtime
            .block_on(Application::open(directory.path(), true))
            .unwrap();
        let fixture = runtime.block_on(economy_fixture(&application, directory.path()));
        let mut window = create_window(
            application,
            &runtime,
            directory.path().join("window.activate"),
        )
        .unwrap();
        window
            .set_initial_property("fixture", &QString::from(fixture.to_string()))
            .load_qml(include_bytes!("../../tests/qml/economy_with_cli.qml"));
        assert_eq!(window.run(), 0);
    }

    #[cfg(feature = "cli")]
    async fn economy_fixture(app: &Application, dir: &std::path::Path) -> Value {
        use belladonna::application::{
            ObligationDirection, ObligationDraft, PurchaseDraft, RepaymentPart, SettlementDraft,
        };

        let connection = app.add_archive("Архив", "fixture").await.unwrap();
        let archive = dir.join("archive.json");
        std::fs::write(
            &archive,
            json!({
                "version":1,
                "receipts": {"receipt":{"createdDate":"2026-03-28T15:00:00","totalSum":"1000.00"}},
                "fiscalData":{"receipt":{"operationType":1, "items":[
                    {"name":"Молоко","sum":10_000},{"name":"Хлеб","sum":5_000},
                    {"name":"Мясо","sum":70_000},{"name":"Овощи","sum":15_000}]}}
            })
            .to_string(),
        )
        .unwrap();
        app.import_archive(&connection, &archive).await.unwrap();
        let report = app.get_expense_report(None, None).await.unwrap();
        let document = app
            .get_document(report.expenses[0].receipt_id.as_deref().unwrap())
            .await
            .unwrap();
        let purchase = app
            .record_purchase(PurchaseDraft {
                title: "Продукты".into(),
                acquired_on: "2026-03-28".into(),
                currency_code: Some("RUB".into()),
                amount_minor: 100_000,
            })
            .await
            .unwrap();
        let party = app.register_counterparty("Поставщик").await.unwrap();
        let obligation = app
            .register_obligation(ObligationDraft {
                purchase_id: Some(purchase.id.clone()),
                counterparty_id: party,
                direction: ObligationDirection::Payable,
                currency_code: "RUB".into(),
                amount_minor: 100_000,
            })
            .await
            .unwrap();

        let initial = economy_payment(app, "2026-03-15", 80_000).await;
        app.confirm_settlement(
            &initial,
            SettlementDraft {
                command_id: "initial-fixture".into(),
                payment_revision: 1,
                parts: vec![RepaymentPart {
                    obligation_id: obligation.id.clone(),
                    obligation_revision: 1,
                    amount_minor: 80_000,
                    currency_code: None,
                }],
            },
        )
        .await
        .unwrap();
        let payment = economy_payment(app, "2026-03-29", 70_000).await;
        let command = dir.join("settlement.json");
        std::fs::write(&command, json!({
            "command_id":"cli-fixture", "payment_revision":1,
            "parts":[{"kind":"repayment", "obligation_id":obligation.id, "obligation_revision":2,
                "amount_minor":20_000}]
        }).to_string()).unwrap();
        let url = serve_cli_settlement(dir, &payment, &command).await;
        json!({"purchase":purchase.id, "payment":payment, "document":document, "apply_url":url})
    }

    #[cfg(feature = "cli")]
    async fn economy_payment(app: &Application, date: &str, amount_minor: i64) -> String {
        use belladonna::application::{PaymentDirection, PaymentDraft};
        app.register_payment(PaymentDraft {
            paid_on: date.into(),
            direction: PaymentDirection::Outgoing,
            currency_code: "RUB".into(),
            amount_minor,
        })
        .await
        .unwrap()
        .id
    }

    #[cfg(feature = "cli")]
    async fn serve_cli_settlement(
        dir: &std::path::Path,
        payment: &str,
        command: &std::path::Path,
    ) -> String {
        let test = std::env::current_exe().unwrap();
        let executable = test.parent().unwrap().parent().unwrap().join("belladonna");
        assert!(
            executable.is_file(),
            "Build the CLI before the shared-catalog fixture"
        );
        let (dir, payment, command) =
            (dir.to_path_buf(), payment.to_owned(), command.to_path_buf());
        let handler = move || async move {
            use axum::http::StatusCode;
            let result = tokio::process::Command::new(executable)
                .arg("--data-dir")
                .arg(dir)
                .args(["--format", "json", "payments", "settle", "--id", &payment])
                .arg("--input")
                .arg(command)
                .output()
                .await;
            if result.is_ok_and(|output| output.status.success()) {
                StatusCode::OK
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = axum::Router::new().route("/apply", axum::routing::get(handler));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        format!("http://{address}/apply")
    }
}
