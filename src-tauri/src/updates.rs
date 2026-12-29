use std::fs::File;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

struct Pending {
    session: File,
    ready: Mutex<Option<(Update, Vec<u8>)>>,
}

fn session(app: &AppHandle) -> tauri::Result<File> {
    let dir = app.path().app_local_data_dir()?;
    std::fs::create_dir_all(&dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("update.lock"))?;
    file.try_lock_shared().map_err(std::io::Error::from)?;
    Ok(file)
}

pub fn start(app: &AppHandle) {
    let Ok(session) = session(app) else {
        return;
    };
    app.manage(Pending {
        session,
        ready: Mutex::new(None),
    });
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(updater) = app
            .updater_builder()
            .restart_after_install(false)
            .timeout(Duration::from_secs(120))
            .build()
        else {
            return;
        };
        loop {
            if let Ok(Some(update)) = tauri::async_runtime::block_on(updater.check()) {
                if let Ok(bytes) = tauri::async_runtime::block_on(update.download(|_, _| {}, || {}))
                {
                    *app.state::<Pending>().ready.lock().unwrap() = Some((update, bytes));
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

fn last_session(file: &File) -> bool {
    file.unlock().is_ok() && file.try_lock().is_ok()
}

pub fn install(app: &AppHandle) {
    let Some(pending) = app.try_state::<Pending>() else {
        return;
    };
    if let Some((update, bytes)) = pending.ready.lock().unwrap().take() {
        if last_session(&pending.session) {
            let _ = update.install(bytes);
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_reel_window_can_install() {
        let path = std::env::temp_dir().join(format!("reel-update-{}.lock", std::process::id()));
        let first = File::create(&path).unwrap();
        let second = File::open(&path).unwrap();
        first.try_lock_shared().unwrap();
        second.try_lock_shared().unwrap();
        assert!(!last_session(&first));
        assert!(last_session(&second));
        drop((first, second));
        std::fs::remove_file(path).unwrap();
    }
}
