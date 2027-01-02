//! Installs an update from its .rpm, which the updater plugin cannot do where RPM
//! refuses a package without an OpenPGP signature.

use tauri::AppHandle;
use tauri::ipc::Channel;

/// Downloads the newest release's .rpm and installs it, reporting the download from 0 to 1.
#[tauri::command]
pub async fn install_rpm(app: AppHandle, progress: Channel<f64>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::install(app, progress).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, progress);
        Err("An .rpm can only be installed on Linux.".into())
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod linux {
    use std::process::Stdio;

    use tauri::ipc::Channel;
    use tauri::{AppHandle, Manager};
    use tauri_plugin_updater::UpdaterExt;

    use crate::watch::AppState;

    /// The bytes every .rpm file starts with.
    const RPM_MAGIC: [u8; 4] = [0xed, 0xab, 0xee, 0xdb];

    /// The exit code pkexec gives when the password prompt is dismissed.
    const DISMISSED: i32 = 126;

    fn fail(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    pub async fn install(app: AppHandle, progress: Channel<f64>) -> Result<(), String> {
        // Sample data runs without the updater.
        if app.state::<AppState>().demo {
            return Err("Sample data does not update.".into());
        }
        let update = app
            .updater()
            .map_err(fail)?
            .check()
            .await
            .map_err(fail)?
            .ok_or("There is no newer release to install.")?;

        let mut got = 0u64;
        let bytes = update
            .download(
                |chunk, total| {
                    got += chunk as u64;
                    if let Some(total) = total.filter(|total| *total > 0) {
                        let _ = progress.send((got as f64 / total as f64).min(1.0));
                    }
                },
                || {},
            )
            .await
            .map_err(fail)?;
        let _ = progress.send(1.0);
        if !bytes.starts_with(&RPM_MAGIC) {
            return Err("The release has no .rpm package for this computer.".into());
        }

        let dir = tempfile::Builder::new()
            .prefix("birdfeeder-update-")
            .tempdir()
            .map_err(fail)?;
        let package = dir.path().join("birdfeeder.rpm");
        std::fs::write(&package, &bytes).map_err(fail)?;

        // The download was checked against the updater's key, and the package carries
        // no OpenPGP signature for rpm to check.
        let output = tokio::process::Command::new("pkexec")
            .args(["rpm", "--upgrade", "--nosignature"])
            .arg(&package)
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| format!("pkexec could not be started: {e}"))?;
        outcome(output.status.code(), &output.stderr)
    }

    /// Whether the install worked, with what rpm or pkexec said when it did not.
    pub(crate) fn outcome(code: Option<i32>, stderr: &[u8]) -> Result<(), String> {
        match code {
            Some(0) => Ok(()),
            Some(DISMISSED) => Err("The password prompt was closed.".into()),
            _ => {
                let said = String::from_utf8_lossy(stderr)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if said.is_empty() {
                    Err("rpm stopped without saying why.".into())
                } else {
                    Err(said)
                }
            }
        }
    }
}
