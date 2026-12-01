use crate::application::NotificationSink;
use crate::{Error, Result};
use std::path::{Path, PathBuf};

pub struct DesktopNotifier;

#[async_trait::async_trait]
impl NotificationSink for DesktopNotifier {
    async fn notify(&self, directory: &Path) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            let mut action = tokio::process::Command::new(std::env::current_exe()?);
            action
                .arg("--data-dir")
                .arg(directory)
                .arg("reminder-action");
            spawn_notifier(&mut action).await
        }
        #[cfg(target_os = "macos")]
        {
            let executable = std::env::current_exe()?;
            let binaries = executable.parent().ok_or(Error::DesktopUnavailable)?;
            let contents = binaries.parent().ok_or(Error::DesktopUnavailable)?;
            let helper =
                contents.join("Helpers/BelladonaReminder.app/Contents/MacOS/BelladonaReminder");
            let mut action = tokio::process::Command::new(helper);
            action.arg(binaries.join("belladonna")).arg(directory);
            spawn_notifier(&mut action).await
        }
        #[cfg(target_os = "windows")]
        {
            super::desktop_windows::show(directory).await
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = directory;
            Err(Error::DesktopUnavailable)
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn spawn_notifier(action: &mut tokio::process::Command) -> Result<()> {
    use tokio::io::AsyncBufReadExt as _;

    let mut action = action
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let stdout = action.stdout.take().ok_or(Error::DesktopUnavailable)?;
    let mut line = String::new();
    if !matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(8),
            tokio::io::BufReader::new(stdout).read_line(&mut line)
        )
        .await,
        Ok(Ok(_))
    ) || line.trim() != "ready"
    {
        let _ = action.kill().await;
        return Err(Error::DesktopUnavailable);
    }
    tokio::spawn(async move {
        let _ = action.wait().await;
    });
    Ok(())
}

/// Starts the desktop binary for this directory.
///
/// # Errors
/// Returns an error when the desktop binary cannot be started.
pub fn open_window(directory: &Path) -> Result<()> {
    let own_executable = std::env::current_exe()?;
    let executable = std::env::var_os("BELLADONA_GUI_BINARY").map_or_else(
        || own_executable.with_file_name(format!("belladonna-gui{}", std::env::consts::EXE_SUFFIX)),
        PathBuf::from,
    );
    let mut command = std::process::Command::new(&executable);
    #[cfg(target_os = "windows")]
    if let Some(directory) = executable.parent() {
        for (variable, name) in [
            ("PLAYWRIGHT_DRIVER_PATH", "playwright"),
            ("PLAYWRIGHT_BROWSERS_PATH", "browsers"),
        ] {
            let path = directory.join(name);
            if path.is_dir() && std::env::var_os(variable).is_none() {
                command.env(variable, path);
            }
        }
    }
    command
        .arg("--data-dir")
        .arg(directory)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| Error::DesktopUnavailable)?;
    Ok(())
}

/// Shows a notification and waits for the desktop service to deliver its action.
///
/// # Errors
/// Returns an error if the notification service or the GUI cannot be reached.
#[cfg(target_os = "linux")]
pub fn run_notification_action(directory: &Path) -> Result<()> {
    use dbus::Message;
    use dbus::arg::{PropMap, Variant};
    use dbus::blocking::Connection;
    use dbus::message::MatchRule;
    use std::io::Write as _;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    const SERVICE: &str = "org.freedesktop.Notifications";
    const OBJECT: &str = "/org/freedesktop/Notifications";
    const TTL: i32 = 120_000;
    let connection = Connection::new_session().map_err(|_| Error::DesktopUnavailable)?;
    let bus = connection.with_proxy(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        Duration::from_secs(5),
    );
    let _: (u32,) = bus
        .method_call(
            "org.freedesktop.DBus",
            "StartServiceByName",
            (SERVICE, 0u32),
        )
        .or_else(|_| {
            bus.method_call::<(String,), _, _, _>(
                "org.freedesktop.DBus",
                "GetNameOwner",
                (SERVICE,),
            )
            .map(|_| (2u32,))
        })
        .map_err(|_| Error::DesktopUnavailable)?;
    let (owner,): (String,) = bus
        .method_call("org.freedesktop.DBus", "GetNameOwner", (SERVICE,))
        .map_err(|_| Error::DesktopUnavailable)?;
    let (events, receiver) = mpsc::channel();
    for member in ["ActionInvoked", "NotificationClosed"] {
        let events = events.clone();
        let rule = MatchRule::new_signal(SERVICE, member)
            .with_path(OBJECT)
            .with_sender(owner.clone());
        connection
            .add_match::<(), _>(rule, move |(), _, message: &Message| {
                if let Some(id) = message.get1::<u32>() {
                    let action = message.get2::<u32, &str>().1.map(str::to_owned);
                    let _ = events.send((id, action));
                }
                true
            })
            .map_err(|_| Error::DesktopUnavailable)?;
    }
    let notifications = connection.with_proxy(SERVICE, OBJECT, Duration::from_secs(5));
    let mut hints = PropMap::new();
    hints.insert(
        "desktop-entry".to_owned(),
        Variant(Box::new("belladonna".to_owned())),
    );
    let (id,): (u32,) = notifications
        .method_call(
            SERVICE,
            "Notify",
            (
                "Белладона",
                0u32,
                "belladonna",
                "Пора синхронизировать расходы",
                "Откройте Белладону, чтобы выбрать подключения и запустить обмен.",
                vec!["open", "Открыть синхронизацию"],
                hints,
                TTL,
            ),
        )
        .map_err(|_| Error::DesktopUnavailable)?;
    println!("ready");
    std::io::stdout().flush()?;
    let deadline = Instant::now() + Duration::from_millis(u64::try_from(TTL).unwrap_or_default());
    while Instant::now() < deadline {
        connection
            .process(Duration::from_secs(1))
            .map_err(|_| Error::DesktopUnavailable)?;
        while let Ok((notification, action)) = receiver.try_recv() {
            if notification == id {
                return if action.as_deref() == Some("open") {
                    open_window(directory)
                } else {
                    Ok(())
                };
            }
        }
    }
    Ok(())
}
