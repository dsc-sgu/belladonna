#[path = "desktop/models.rs"]
mod models;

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
                    Err(error) => (Value::Null, error.to_string()),
                };
                if action == "report"
                    && error.is_empty()
                    && let Some(context) = &desktop.context
                {
                    context.expenses.borrow_mut().replace(&data["expenses"]);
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
                        context.connections.borrow_mut().replace(rows);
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
            app.get_receipt(required(input, "id")?).await?,
        )?),
        "matches" => Ok(serde_json::to_value(
            app.find_expense_matches(required(input, "id")?).await?,
        )?),
        "confirm_match" => {
            app.confirm_expense_match(required(input, "manual")?, required(input, "position")?)
                .await?;
            Ok(Value::Null)
        }
        "owners" => Ok(serde_json::to_value(
            app.eligible_field_owners(required(input, "id")?, required(input, "field")?)
                .await?,
        )?),
        "assign_owner" => {
            app.assign_field_owner(
                required(input, "id")?,
                required(input, "field")?,
                required(input, "connection")?,
            )
            .await?;
            Ok(Value::Null)
        }
        _ => connection_command(app, action, input).await,
    }
}

async fn connection_command(app: &Application, action: &str, input: &Value) -> Result<Value> {
    use belladonna::application::AnytypeCredential;

    let credential = if let Some(token) = input["token"].as_str().filter(|token| !token.is_empty())
    {
        AnytypeCredential::Input(token)
    } else {
        AnytypeCredential::Saved(input["id"].as_str().unwrap_or_default())
    };
    match action {
        "settings" => Ok(serde_json::to_value(
            app.get_connection_settings(required(input, "id")?).await?,
        )?),
        "spaces" => Ok(serde_json::to_value(
            app.inspect_anytype(required(input, "base_url")?, credential)
                .await?,
        )?),
        "types" => Ok(serde_json::to_value(
            app.list_anytype_types(
                required(input, "base_url")?,
                credential,
                required(input, "space_id")?,
            )
            .await?,
        )?),
        "fields" => Ok(serde_json::to_value(
            app.list_anytype_fields(
                required(input, "base_url")?,
                credential,
                required(input, "space_id")?,
                required(input, "type")?,
            )
            .await?,
        )?),
        "save_connection" => save_connection(app, input, credential).await,
        _ => Err(Error::Invalid("Неизвестная команда интерфейса")),
    }
}

async fn save_connection(
    app: &Application,
    input: &Value,
    credential: belladonna::application::AnytypeCredential<'_>,
) -> Result<Value> {
    let provider = required(input, "provider")?;
    let name = required(input, "name")?;
    if provider == "anytype" {
        let draft = serde_json::from_value(input.clone())?;
        return Ok(serde_json::to_value(
            app.save_anytype(&draft, credential).await?,
        )?);
    }
    if let Some(id) = input["id"].as_str() {
        let revision = input["expected_revision"]
            .as_i64()
            .ok_or(Error::Invalid("Обновите настройки подключения"))?;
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
    window.load_qml_from_file("qrc:/belladona/Main.qml");
    Ok(window.run())
}

unsafe extern "C" {
    fn belladona_set_window_icon();
}
