use belladonna::finance::{Error, Result, Store};
use clap::Parser;
use qtbridge::{QApp, QmlObject, qobject};
use serde_json::Value;
use std::{cell::RefCell, path::PathBuf, process::ExitCode, rc::Rc};

#[derive(Parser)]
struct Arguments {
    #[arg(long)]
    data_dir: Option<PathBuf>,
}

#[derive(Default)]
pub struct Dashboard {
    root: PathBuf,
    raw: String,
    report: Value,
    busy: bool,
    notice: String,
}

#[qobject]
impl Dashboard {
    qproperty!("raw", Member = raw, Notify = changed);
    qproperty!("report", Member = report, Notify = changed);
    qproperty!("busy", Member = busy, Notify = changed);
    qproperty!("notice", Member = notice, Notify = changed);

    #[qsignal]
    fn changed(&mut self);

    #[qslot]
    fn refresh(&mut self, rebuild: bool) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.changed();
        let store = Store::new(&self.root);
        let handle = self.get_thread_handle();
        std::thread::spawn(move || {
            let result = if rebuild {
                store.rebuild()
            } else {
                store.report()
            }
            .and_then(|report| Ok(serde_json::to_value(report)?))
            .map_err(|e| e.to_string());
            handle.invoke_mut(move |dashboard| {
                dashboard.busy = false;
                match result {
                    Ok(report) => {
                        dashboard.report = report;
                        dashboard.notice.clear();
                    }
                    Err(message) => dashboard.notice = message,
                }
                dashboard.changed();
            });
        });
    }
}

fn run() -> Result<i32> {
    let root = Arguments::parse()
        .data_dir
        .or_else(belladonna::default_data_directory)
        .ok_or(Error::Invalid("Укажите каталог данных через --data-dir"))?;
    let store = Store::new(&root);
    store.init()?;
    let mut window = QApp::new();
    if !qtbridge::qresource::register_bytes(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/belladonna.rcc"
    ))) {
        return Err(Error::Invalid("Не удалось загрузить ресурсы Qt"));
    }
    let model = Rc::new(RefCell::new(Dashboard {
        raw: root.join("raw").display().to_string(),
        root,
        report: serde_json::json!({}),
        ..Dashboard::default()
    }));
    window.set_initial_object("dashboard", model.clone());
    window.load_qml_from_file("qrc:/belladona/Parquet.qml");
    if store.path().is_file() {
        model.borrow_mut().refresh(false);
    }
    Ok(window.run())
}

pub(super) fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
