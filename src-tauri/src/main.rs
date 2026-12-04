#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod job;
mod player;

use player::{Action, LegacyPreferences, Player, Transport, View, OBSERVED};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command};
use std::sync::{mpsc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

struct Conn {
    reader: BufReader<File>,
    writer: File,
    last_id: u64,
}

impl Conn {
    fn connect(pipe: &str) -> Result<Conn, String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match OpenOptions::new().read(true).write(true).open(pipe) {
                Ok(writer) => {
                    let reader = BufReader::new(writer.try_clone().map_err(|e| e.to_string())?);
                    return Ok(Conn {
                        reader,
                        writer,
                        last_id: 0,
                    });
                }
                Err(e) if Instant::now() > deadline => {
                    return Err(format!("mpv did not open its control pipe: {e}"));
                }
                Err(_) => thread::sleep(Duration::from_millis(25)),
            }
        }
    }
}

impl Transport for Conn {
    fn request(&mut self, command: Value) -> Result<Value, String> {
        self.last_id += 1;
        let id = self.last_id;
        writeln!(
            self.writer,
            "{}",
            json!({ "command": command, "request_id": id })
        )
        .map_err(|e| e.to_string())?;
        let mut line = String::new();
        loop {
            line.clear();
            if self
                .reader
                .read_line(&mut line)
                .map_err(|e| e.to_string())?
                == 0
            {
                return Err("mpv closed the connection".into());
            }
            let Ok(mut message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["request_id"] == id {
                return match message["error"].as_str() {
                    Some("success") => Ok(message["data"].take()),
                    other => Err(other.unwrap_or("unknown mpv error").to_string()),
                };
            }
        }
    }
}

type Reply = mpsc::Sender<Result<View, String>>;
enum Work {
    Snapshot(LegacyPreferences, Reply),
    Action(Action, Reply),
    Event(Value),
    ExportPlaylist(Option<String>, Option<std::path::PathBuf>, Reply),
    Markers(String, player::markers::Markers),
    Shutdown(mpsc::Sender<()>),
}

struct Engine {
    sender: mpsc::SyncSender<Work>,
    child: Mutex<Child>,
}

impl Engine {
    fn start(app: &tauri::App) -> Result<Engine, String> {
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
            .map(std::path::PathBuf::from)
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
        let mut child = command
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

        let connections =
            Conn::connect(&pipe).and_then(|conn| Conn::connect(&pipe).map(|events| (conn, events)));
        let (conn, events) = match connections {
            Ok(connections) => connections,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let (sender, receiver) = mpsc::sync_channel(256);
        let event_sender = sender.clone();
        thread::spawn(move || pump_events(events, event_sender));
        let handle = app.handle().clone();
        let files = std::env::args()
            .skip(1)
            .filter(|arg| !arg.starts_with("--"))
            .collect();
        let preferences_path = config_root.join("preferences.json");
        let marker_sender = sender.clone();
        let analyzer = player::markers::spawn_analyzer(
            exe.clone(),
            preferences_path.with_file_name("markers.json"),
            move |media, markers| {
                let _ = marker_sender.send(Work::Markers(media, markers));
            },
        );
        thread::spawn(move || {
            run_player(
                Player::new(conn, preferences_path),
                receiver,
                handle,
                files,
                analyzer,
            )
        });
        Ok(Engine {
            sender,
            child: Mutex::new(child),
        })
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

fn run_player(
    mut player: Player<Conn>,
    receiver: mpsc::Receiver<Work>,
    app: AppHandle,
    files: Vec<String>,
    analyzer: mpsc::Sender<String>,
) {
    if let Err(error) = player.initialize(files) {
        let _ = app.emit("player-notice", error);
    }
    let mut deferred = VecDeque::new();
    let mut last_save = Instant::now();
    let mut state_revision = player.revision();
    let mut save_failed = false;
    let mut analyzed_path = None;
    let mut progress_due = false;
    let mut last_progress = Instant::now();
    let mut save_preferences = |player: &mut Player<Conn>| match player.save() {
        Ok(()) => save_failed = false,
        Err(error) if !save_failed => {
            save_failed = true;
            let _ = app.emit(
                "player-notice",
                format!("Could not save player data: {error}"),
            );
        }
        Err(_) => {}
    };
    loop {
        let work = deferred
            .pop_front()
            .map(Ok)
            .unwrap_or_else(|| receiver.recv_timeout(Duration::from_millis(100)));
        match work {
            Ok(Work::Snapshot(legacy, reply)) => {
                if let Err(error) = player.migrate(legacy) {
                    let _ = app.emit(
                        "player-notice",
                        format!("Could not import player preferences: {error}"),
                    );
                }
                save_preferences(&mut player);
                let view = player.view();
                state_revision = view.revision;
                let _ = app.emit("player-state", &view);
                let _ = reply.send(Ok(view));
            }
            Ok(Work::Action(action, reply)) => {
                let (action, replies) =
                    coalesce_seek_previews(action, reply, &receiver, &mut deferred);
                let dispatched = player.dispatch(action);
                state_revision = player.revision();
                let result = match dispatched {
                    Ok(notice) => {
                        if let Some(notice) = notice {
                            let _ = app.emit("player-notice", notice);
                        }
                        let view = player.view();
                        let _ = app.emit("player-state", &view);
                        Ok(view)
                    }
                    Err(error) => {
                        let _ = app.emit("player-state", player.view());
                        Err(error)
                    }
                };
                if let Some((last, rest)) = replies.split_last() {
                    for reply in rest {
                        let _ = reply.send(result.clone());
                    }
                    let _ = last.send(result);
                }
            }
            Ok(Work::Event(message)) => {
                let progress_only = message["event"] == "property-change"
                    && matches!(
                        message["name"].as_str(),
                        Some("time-pos" | "demuxer-cache-time")
                    );
                let previous = player.revision();
                match player.event(message) {
                    Ok(Some(notice)) => {
                        let _ = app.emit("player-notice", notice);
                    }
                    Err(error) => {
                        let _ = app.emit(
                            "player-notice",
                            format!("Could not apply subtitle appearance: {error}"),
                        );
                    }
                    _ => {}
                }
                if player.revision() != previous {
                    if progress_only {
                        progress_due = true;
                    } else {
                        state_revision = player.revision();
                        let _ = app.emit("player-state", player.view());
                    }
                }
            }
            Ok(Work::ExportPlaylist(name, path, reply)) => {
                let result = if let Some(path) = path {
                    player.export_playlist(name.as_deref(), &path).map(|()| {
                        let _ = app.emit("player-notice", "Playlist exported");
                        player.view()
                    })
                } else {
                    Ok(player.view())
                };
                let _ = reply.send(result);
            }
            Ok(Work::Markers(media, markers)) => {
                let previous = player.revision();
                player.set_markers(media, markers);
                if player.revision() != previous {
                    state_revision = player.revision();
                    let _ = app.emit("player-state", player.view());
                }
            }
            Ok(Work::Shutdown(reply)) => {
                save_preferences(&mut player);
                player.shutdown();
                let _ = reply.send(());
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if progress_due && last_progress.elapsed() >= Duration::from_millis(200) {
            progress_due = false;
            last_progress = Instant::now();
            let _ = app.emit("player-progress", player.progress(state_revision));
        }
        let intro_changed = std::mem::take(&mut player.intro_changed);
        if intro_changed || player.state.path != analyzed_path {
            analyzed_path = player.state.path.clone();
            if let Some(media) = &analyzed_path {
                let _ = analyzer.send(media.clone());
            }
        }
        if last_save.elapsed() >= Duration::from_millis(300) {
            save_preferences(&mut player);
            last_save = Instant::now();
        }
    }
}

fn coalesce_seek_previews(
    mut action: Action,
    reply: Reply,
    receiver: &mpsc::Receiver<Work>,
    deferred: &mut VecDeque<Work>,
) -> (Action, Vec<Reply>) {
    let mut replies = vec![reply];
    if matches!(action, Action::Seek { exact: false, .. }) {
        while let Ok(next) = receiver.try_recv() {
            match next {
                Work::Action(next_action @ Action::Seek { exact: false, .. }, reply) => {
                    action = next_action;
                    replies.push(reply);
                }
                other => {
                    deferred.push_back(other);
                    break;
                }
            }
        }
    }
    (action, replies)
}

fn pump_events(mut conn: Conn, sender: mpsc::SyncSender<Work>) {
    for (id, name) in OBSERVED.iter().enumerate() {
        let _ = writeln!(
            conn.writer,
            "{}",
            json!({ "command": ["observe_property", id + 1, name] })
        );
    }
    for line in conn.reader.lines() {
        let Ok(line) = line else { break };
        if let Ok(message) = serde_json::from_str::<Value>(&line) {
            if message.get("event").is_some() && sender.send(Work::Event(message)).is_err() {
                return;
            }
        }
    }
    let _ = sender.send(Work::Event(json!({ "event": "engine-exit" })));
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
            let dialog = app
                .dialog()
                .file()
                .set_title("Export playlist")
                .add_filter("M3U8 playlist", &["m3u8"])
                .set_file_name(filename);
            let dialog = if let Some(window) = app.get_webview_window("main") {
                dialog.set_parent(&window)
            } else {
                dialog
            };
            dialog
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
            let dialog = app.dialog().file();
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
    let quiet = std::env::args().skip(1).any(|arg| arg == "--quiet");
    let mut context = tauri::generate_context!();
    if quiet {
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
            window.focus = false;
        }
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            match Engine::start(app) {
                Ok(engine) => {
                    app.manage(engine);
                }
                Err(error) if quiet => return Err(error.into()),
                Err(error) => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.hide();
                    }
                    let handle = app.handle().clone();
                    app.dialog()
                        .message(format!(
                            "{error}\n\nRun scripts/fetch-mpv.ps1 or install mpv."
                        ))
                        .title("Reel cannot start")
                        .kind(MessageDialogKind::Error)
                        .show(move |_| handle.exit(1));
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event {
                if let Some(engine) = window.try_state::<Engine>() {
                    engine.shutdown();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![player_action, player_snapshot])
        .run(context)
        .expect("error while running Reel");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_seek_previews_coalesce_without_crossing_the_exact_commit() {
        let (sender, receiver) = mpsc::channel();
        let (reply, _) = mpsc::channel();
        for fraction in [0.2, 0.3] {
            sender
                .send(Work::Action(
                    Action::Seek {
                        fraction,
                        exact: false,
                    },
                    reply.clone(),
                ))
                .unwrap();
        }
        sender
            .send(Work::Action(
                Action::Seek {
                    fraction: 0.4,
                    exact: true,
                },
                reply.clone(),
            ))
            .unwrap();
        sender
            .send(Work::Action(
                Action::Seek {
                    fraction: 0.5,
                    exact: false,
                },
                reply.clone(),
            ))
            .unwrap();
        let mut deferred = VecDeque::new();
        let (action, replies) = coalesce_seek_previews(
            Action::Seek {
                fraction: 0.1,
                exact: false,
            },
            reply,
            &receiver,
            &mut deferred,
        );
        assert!(matches!(
            action,
            Action::Seek {
                fraction: 0.3,
                exact: false
            }
        ));
        assert_eq!(replies.len(), 3);
        assert!(matches!(
            deferred.pop_front(),
            Some(Work::Action(
                Action::Seek {
                    fraction: 0.4,
                    exact: true
                },
                _
            ))
        ));
        assert!(matches!(
            receiver.try_recv(),
            Ok(Work::Action(
                Action::Seek {
                    fraction: 0.5,
                    exact: false
                },
                _
            ))
        ));
    }

    #[test]
    fn seek_previews_preserve_intervening_native_events() {
        let (sender, receiver) = mpsc::channel();
        let (reply, _) = mpsc::channel();
        sender
            .send(Work::Event(json!({"event":"file-loaded"})))
            .unwrap();
        sender
            .send(Work::Action(
                Action::Seek {
                    fraction: 0.3,
                    exact: false,
                },
                reply.clone(),
            ))
            .unwrap();
        let mut deferred = VecDeque::new();
        let (action, replies) = coalesce_seek_previews(
            Action::Seek {
                fraction: 0.1,
                exact: false,
            },
            reply,
            &receiver,
            &mut deferred,
        );
        assert!(matches!(
            action,
            Action::Seek {
                fraction: 0.1,
                exact: false
            }
        ));
        assert_eq!(replies.len(), 1);
        assert!(matches!(deferred.pop_front(), Some(Work::Event(_))));
        assert!(receiver.try_recv().is_ok());
    }
}
