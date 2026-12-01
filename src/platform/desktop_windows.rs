use crate::{Error, Result};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SCHEME: &str = "belladonna-reminder:";
const ACTION_LIFETIME: Duration = Duration::from_secs(180);

fn actions() -> Result<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA").ok_or(Error::DesktopUnavailable)?;
    let directory = PathBuf::from(root)
        .join("Belladona")
        .join("notification-actions");
    std::fs::create_dir_all(&directory)?;
    Ok(directory)
}

pub(super) async fn show(directory: &Path) -> Result<()> {
    let actions = actions()?;
    for entry in std::fs::read_dir(&actions)?.filter_map(std::result::Result::ok) {
        if entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|age| age > ACTION_LIFETIME)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let action_path = actions.join(&id);
    let mut entry = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&action_path)?;
    entry.write_all(
        directory
            .to_str()
            .ok_or(Error::DesktopUnavailable)?
            .as_bytes(),
    )?;
    drop(entry);
    let script = std::env::current_exe()?.with_file_name("belladonna-notify.ps1");
    let status = tokio::time::timeout(
        Duration::from_secs(8),
        tokio::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(script)
            .arg("-Activation")
            .arg(format!("{SCHEME}{id}"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await;
    if matches!(status, Ok(Ok(status)) if status.success()) {
        return Ok(());
    }
    let _ = std::fs::remove_file(action_path);
    Err(Error::DesktopUnavailable)
}

pub fn activate(uri: &str) -> Result<()> {
    let token = uri
        .strip_prefix(SCHEME)
        .filter(|value| value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or(Error::Invalid("Некорректное действие уведомления"))?;
    let path = actions()?.join(token);
    let age = std::fs::metadata(&path)?
        .modified()?
        .elapsed()
        .map_err(|_| Error::DesktopUnavailable)?;
    if age > ACTION_LIFETIME {
        return Err(Error::Invalid("Срок действия уведомления истёк"));
    }
    let directory = PathBuf::from(std::fs::read_to_string(&path)?);
    if !directory.is_absolute() {
        return Err(Error::DesktopUnavailable);
    }
    std::fs::remove_file(path)?;
    super::desktop::open_window(&directory)
}
