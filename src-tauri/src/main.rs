#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod job;
mod player;
mod updates;
mod worker;

use player::{Action, LegacyPreferences, Player, View};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::{mpsc, Arc, Mutex, TryLockError};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent, Wry};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder, MessageDialogKind};
use worker::{pump_events, run_player, Conn, Reply, Update, Work};

struct Engine {
    sender: mpsc::SyncSender<Work>,
    child: Arc<Mutex<Child>>,
}

fn connect(pipe: &str, child: &Mutex<Child>) -> Result<Conn, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match OpenOptions::new().read(true).write(true).open(pipe) {
            Ok(pipe) => return Conn::new(pipe).map_err(|e| e.to_string()),
            Err(e) if Instant::now() > deadline => {
                return Err(format!("mpv did not open its control pipe: {e}"));
            }
            Err(_) => {}
        }
        let exited = match child.try_lock() {
            Ok(mut child) => child.try_wait().ok().flatten(),
            Err(TryLockError::WouldBlock | TryLockError::Poisoned(_)) => None,
        };
        if let Some(status) = exited {
            return Err(format!("mpv stopped while it was starting ({status})"));
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn media_argument(argument: OsString) -> String {
    let text = argument.to_string_lossy();
    if text.contains("://") {
        return text.into_owned();
    }
    std::path::absolute(&argument)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| text.into_owned())
}

fn cannot_start(app: &AppHandle, quiet: bool, error: &str) {
    if quiet {
        eprintln!("{error}");
        app.exit(1);
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    let handle = app.clone();
    app.dialog()
        .message(format!(
            "{error}\n\nRun scripts/fetch-mpv.ps1 or install mpv."
        ))
        .title("Reel cannot start")
        .kind(MessageDialogKind::Error)
        .show(move |_| handle.exit(1));
}

impl Engine {
    fn start(app: &tauri::App, quiet: bool) -> Result<Engine, String> {
        let window = app
            .get_webview_window("main")
            .ok_or("main window missing")?;
        let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
        let paths = app.path();
        let bundled = paths
            .resource_dir()
            .map(|dir| dir.join("mpv").join("mpv.exe"));
        let exe = bundled
            .ok()
            .filter(|p| p.exists())
            .unwrap_or_else(|| "mpv".into());
        let config_override = std::env::var_os("REEL_CONFIG_DIR");
        let config_root = config_override
            .clone()
            .map(PathBuf::from)
            .map(Ok)
            .unwrap_or_else(|| paths.app_config_dir().map_err(|e| e.to_string()))?;
        let config = config_root.join("mpv");
        std::fs::create_dir_all(&config).map_err(|e| e.to_string())?;
        let shots = paths.picture_dir().unwrap_or_else(|_| config.clone());
        let pipe = format!(r"\\.\pipe\reel-{}", std::process::id());

        let mut command = Command::new(&exe);
        if config_override.is_some() {
            command.arg(format!(
                "--watch-later-directory={}",
                config.join("watch_later").display()
            ));
        }
        let child = command
            .arg(format!("--wid={hwnd}"))
            .arg(format!("--input-ipc-server={pipe}"))
            .arg(format!("--config-dir={}", config.display()))
            .arg(format!("--screenshot-directory={}", shots.display()))
            .args([
                "--idle=yes",
                "--force-window=yes",
                "--keep-open=yes",
                "--osc=no",
                "--osd-level=0",
                "--osd-bar=no",
                "--input-default-bindings=no",
                "--input-vo-keyboard=no",
                "--input-cursor=no",
                "--cursor-autohide=no",
                "--vo=gpu-next",
                "--hwdec=auto-safe",
                "--volume-max=150",
                "--sub-auto=fuzzy",
                "--sub-margin-y=36",
                "--watch-later-options=start,sid,aid,sub-delay,audio-delay",
                "--screenshot-template=%F %wH.%wM.%wS",
            ])
            .spawn()
            .map_err(|e| format!("Could not start mpv ({}): {e}", exe.display()))?;
        job::kill_with_reel(&child);

        let child = Arc::new(Mutex::new(child));
        let (sender, receiver) = mpsc::sync_channel(256);
        let files = std::env::args_os()
            .skip(1)
            .filter(|argument| !argument.to_string_lossy().starts_with("--"))
            .map(media_argument)
            .collect();
        let preferences_path = config_root.join("preferences.json");
        let handle = app.handle().clone();
        let events_sender = sender.clone();
        let starting = child.clone();
        thread::spawn(move || {
            let connections = connect(&pipe, &starting)
                .and_then(|conn| connect(&pipe, &starting).map(|events| (conn, events)));
            let (conn, events) = match connections {
                Ok(connections) => connections,
                Err(error) => {
                    let closing = receiver
                        .try_iter()
                        .any(|work| matches!(work, Work::Shutdown(_)));
                    if !closing {
                        cannot_start(&handle, quiet, &error);
                    }
                    return;
                }
            };
            let markers_sender = events_sender.clone();
            thread::spawn(move || pump_events(events, events_sender));
            let analyzer = player::markers::spawn_analyzer(
                exe,
                preferences_path.with_file_name("markers.json"),
                move |media, markers| {
                    let _ = markers_sender.send(Work::Markers(media, markers));
                },
            );
            run_player(
                Player::new(conn, preferences_path),
                receiver,
                move |update| {
                    let _ = match update {
                        Update::State(view) => handle.emit("player-state", view),
                        Update::Progress(progress) => handle.emit("player-progress", progress),
                        Update::Notice(notice) => handle.emit("player-notice", notice),
                    };
                },
                files,
                analyzer,
            );
        });
        Ok(Engine { sender, child })
    }

    fn shutdown(&self) {
        let (reply, receiver) = mpsc::channel();
        if self.sender.send(Work::Shutdown(reply)).is_ok() {
            let _ = receiver.recv_timeout(Duration::from_secs(3));
        }
        let mut child = self.child.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

async fn request(
    sender: mpsc::SyncSender<Work>,
    work: impl FnOnce(Reply) -> Work + Send + 'static,
) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (reply, receiver) = mpsc::channel();
        sender
            .send(work(reply))
            .map_err(|_| "The player stopped".to_string())?;
        receiver
            .recv()
            .map_err(|_| "The player stopped".to_string())?
    })
    .await
    .map_err(|e| e.to_string())?
}

fn file_dialog(app: &AppHandle) -> FileDialogBuilder<Wry> {
    let dialog = app.dialog().file();
    let window: Option<WebviewWindow> = app.get_webview_window("main");
    match window {
        Some(window) => dialog.set_parent(&window),
        None => dialog,
    }
}

#[tauri::command]
async fn player_action(
    app: AppHandle,
    engine: State<'_, Engine>,
    action: Action,
) -> Result<View, String> {
    if let Action::ExportPlaylist { name } = action {
        let filename = if name.is_some() {
            "playlist.m3u8"
        } else {
            "queue.m3u8"
        };
        let path = tauri::async_runtime::spawn_blocking(move || {
            file_dialog(&app)
                .set_title("Export playlist")
                .add_filter("M3U8 playlist", &["m3u8"])
                .set_file_name(filename)
                .blocking_save_file()
                .map(|path| path.into_path().map_err(|error| error.to_string()))
                .transpose()
        })
        .await
        .map_err(|error| error.to_string())??;
        return request(engine.sender.clone(), move |reply| {
            Work::ExportPlaylist(name, path, reply)
        })
        .await;
    }
    let action = if let Action::OpenFiles { append, subtitles } = action {
        let paths = tauri::async_runtime::spawn_blocking(move || {
            let dialog = file_dialog(&app);
            let dialog = if subtitles {
                dialog.add_filter("Subtitles", player::SUBTITLE_EXTENSIONS)
            } else {
                dialog
                    .add_filter(
                        "Media",
                        &[
                            "mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "flv", "wmv", "mpg",
                            "mpeg", "mp3", "flac", "m4a", "ogg", "opus", "wav", "aac", "wma",
                        ],
                    )
                    .add_filter("All files", &["*"])
            };
            dialog
                .blocking_pick_files()
                .unwrap_or_default()
                .into_iter()
                .map(|path| {
                    path.into_path()
                        .map(|p| p.to_string_lossy().into_owned())
                        .map_err(|e| e.to_string())
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .await
        .map_err(|e| e.to_string())??;
        Action::OpenPaths { paths, append }
    } else {
        action
    };
    request(engine.sender.clone(), move |reply| {
        Work::Action(action, reply)
    })
    .await
}

#[tauri::command]
async fn player_snapshot(
    engine: State<'_, Engine>,
    legacy_preferences: Option<LegacyPreferences>,
) -> Result<View, String> {
    request(engine.sender.clone(), move |reply| {
        Work::Snapshot(legacy_preferences.unwrap_or_default(), reply)
    })
    .await
}

fn main() {
    let quiet = std::env::args_os().skip(1).any(|arg| arg == "--quiet");
    let mut context = tauri::generate_context!();
    if quiet {
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
            window.focus = false;
        }
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            match Engine::start(app, quiet) {
                Ok(engine) => {
                    app.manage(engine);
                    if !cfg!(debug_assertions) && !quiet {
                        updates::start(app.handle());
                    }
                }
                Err(error) => cannot_start(app.handle(), quiet, &error),
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.try_state::<Engine>().is_none() {
                    return;
                }
                api.prevent_close();
                let _ = window.hide();
                let window = window.clone();
                thread::spawn(move || {
                    if let Some(engine) = window.try_state::<Engine>() {
                        engine.shutdown();
                        updates::install(window.app_handle());
                    }
                    let _ = window.destroy();
                });
            }
        })
        .invoke_handler(tauri::generate_handler![player_action, player_snapshot])
        .run(context)
        .expect("error while running Reel");
}
