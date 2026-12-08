//! Launch the host browser without leaking AppImage library overrides into it.
#[cfg(any(target_os = "linux", test))]
fn host_browser_command(
    url: &str,
    appdir: &std::path::Path,
    path: &std::ffi::OsStr,
) -> std::io::Result<std::process::Command> {
    let host_paths = std::env::split_paths(path)
        .filter(|entry| entry.is_absolute() && !entry.starts_with(appdir));
    let mut command = std::process::Command::new("/usr/bin/xdg-open");
    command.arg(url).env(
        "PATH",
        std::env::join_paths(host_paths).map_err(std::io::Error::other)?,
    );
    for key in [
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
        "QT_PLUGIN_PATH",
        "QT_QPA_PLATFORM_PLUGIN_PATH",
    ] {
        command.env_remove(key);
    }
    Ok(command)
}

pub(crate) type LaunchStatus = tokio::sync::oneshot::Receiver<Result<(), String>>;

#[cfg(any(target_os = "linux", test))]
fn launch(mut command: std::process::Command) -> Result<LaunchStatus, String> {
    let mut child = command.spawn().map_err(|_| {
        "Could not run /usr/bin/xdg-open. Install xdg-utils and set a default browser.".to_string()
    })?;
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = match child.wait() {
            Ok(status) if status.success() => Ok(()),
            _ => Err("The system browser launcher failed. Check your default browser in System Settings, then try again.".into()),
        };
        let _ = send.send(result);
    });
    Ok(receive)
}

pub(crate) fn open(app: &tauri::AppHandle, url: String) -> Result<Option<LaunchStatus>, String> {
    #[cfg(target_os = "linux")]
    if let Some(appdir) = std::env::var_os("APPDIR") {
        let path =
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
        let mut command = host_browser_command(&url, std::path::Path::new(&appdir), &path)
            .map_err(|_| "Could not prepare the system browser launcher.".to_string())?;
        command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        return launch(command).map(Some);
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(url, None::<&str>)
        .map(|_| None)
        .map_err(|_| "Could not open your browser. Please try again.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, path::Path};

    #[tokio::test]
    async fn launcher_returns_while_browser_is_running() {
        let directory = tempfile::tempdir().unwrap();
        let release = directory.path().join("release");
        let mut command = std::process::Command::new("/bin/sh");
        // Simulate a browser that stays open until the test releases it.
        command.args([
            "-c",
            "for i in 1 2 3 4 5; do test -e \"$1\" && exit 0; sleep 1; done; exit 1",
            "launcher",
        ]);
        command.arg(&release);
        let mut status = launch(command).unwrap();
        let pending = status.try_recv();
        std::fs::write(&release, []).unwrap();
        assert!(matches!(
            pending,
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(3), status)
                .await
                .unwrap()
                .unwrap()
                .is_ok()
        );
    }

    #[test]
    fn host_launcher_preserves_url_and_removes_appimage_environment() {
        let url = "https://cloud.example/login?a=1&token=private%20value";
        let command = host_browser_command(
            url,
            Path::new("/tmp/app"),
            OsStr::new("/tmp/app/usr/bin:/usr/bin:/tmp/application/bin:relative:"),
        )
        .unwrap();
        assert_eq!(command.get_program(), "/usr/bin/xdg-open");
        assert_eq!(command.get_args().collect::<Vec<_>>(), [OsStr::new(url)]);
        let env = command
            .get_envs()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            env[OsStr::new("PATH")],
            Some(OsStr::new("/usr/bin:/tmp/application/bin"))
        );
        for key in [
            "LD_LIBRARY_PATH",
            "LD_PRELOAD",
            "QT_PLUGIN_PATH",
            "QT_QPA_PLATFORM_PLUGIN_PATH",
        ] {
            assert_eq!(env[OsStr::new(key)], None);
        }
        assert!(!env.contains_key(OsStr::new("DBUS_SESSION_BUS_ADDRESS")));
        assert!(!env.contains_key(OsStr::new("DISPLAY")));
    }
}
