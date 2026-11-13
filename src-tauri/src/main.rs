#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::{json, Map, Value};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

const OBSERVED: &[&str] = &[
    "path",
    "media-title",
    "duration",
    "time-pos",
    "pause",
    "volume",
    "mute",
    "speed",
    "track-list",
    "chapter-list",
    "playlist",
    "loop-file",
    "loop-playlist",
    "idle-active",
    "seeking",
    "paused-for-cache",
    "demuxer-cache-time",
    "video-params",
];

/// One client connection to mpv's JSON IPC pipe.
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
                    return Ok(Conn { reader, writer, last_id: 0 });
                }
                Err(e) if Instant::now() > deadline => {
                    return Err(format!("mpv did not open its control pipe: {e}"));
                }
                // The pipe does not exist until mpv has started, and is briefly busy between clients.
                Err(_) => thread::sleep(Duration::from_millis(25)),
            }
        }
    }

    fn request(&mut self, command: Value) -> Result<Value, String> {
        self.last_id += 1;
        let id = self.last_id;
        writeln!(self.writer, "{}", json!({ "command": command, "request_id": id }))
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Err("mpv closed the connection".into());
            }
            let Ok(mut message) = serde_json::from_str::<Value>(&line) else { continue };
            if message["request_id"] == id {
                return match message["error"].as_str() {
                    Some("success") => Ok(message["data"].take()),
                    other => Err(other.unwrap_or("unknown mpv error").to_string()),
                };
            }
        }
    }
}

struct Engine {
    conn: Mutex<Conn>,
    child: Mutex<Child>,
}

impl Engine {
    fn start(app: &tauri::App) -> Result<Engine, String> {
        let window = app.get_webview_window("main").ok_or("main window missing")?;
        let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
        let paths = app.path();
        let bundled = paths.resource_dir().map(|dir| dir.join("mpv").join("mpv.exe"));
        let exe = bundled.ok().filter(|p| p.exists()).unwrap_or_else(|| "mpv".into());
        let config = paths.app_config_dir().map_err(|e| e.to_string())?.join("mpv");
        std::fs::create_dir_all(&config).map_err(|e| e.to_string())?;
        let shots = paths.picture_dir().unwrap_or_else(|_| config.clone());
        let pipe = format!(r"\\.\pipe\reel-{}", std::process::id());

        let child = Command::new(&exe)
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
                "--sub-font=Segoe UI Semibold",
                "--sub-font-size=42",
                "--sub-border-size=2",
                "--sub-margin-y=36",
                "--watch-later-options=start,sid,aid,sub-delay,audio-delay",
                "--screenshot-template=%F %wH.%wM.%wS",
            ])
            .spawn()
            .map_err(|e| format!("Could not start mpv ({}): {e}", exe.display()))?;

        let conn = Conn::connect(&pipe)?;
        // Events get their own connection: reads and writes on one pipe handle block each other.
        let events = Conn::connect(&pipe)?;
        let handle = app.handle().clone();
        thread::spawn(move || pump_events(events, handle));
        Ok(Engine { conn: Mutex::new(conn), child: Mutex::new(child) })
    }

    fn shutdown(&self) {
        let mut conn = self.conn.lock().unwrap();
        let mut number = |name: &str| {
            conn.request(json!(["get_property", name])).ok().and_then(|v| v.as_f64())
        };
        let resume = should_resume(number("time-pos"), number("duration"));
        if !resume {
            let _ = conn.request(json!(["delete-watch-later-config"]));
        }
        let _ = conn.request(json!([if resume { "quit-watch-later" } else { "quit" }]));
        drop(conn);

        let mut child = self.child.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
    }
}

/// Resume next time only for long media stopped in the middle, never for clips or finished files.
fn should_resume(position: Option<f64>, duration: Option<f64>) -> bool {
    matches!((position, duration), (Some(p), Some(d)) if d >= 120.0 && p >= 10.0 && p <= d - 10.0)
}

fn pump_events(mut conn: Conn, app: AppHandle) {
    for (id, name) in OBSERVED.iter().enumerate() {
        let _ = writeln!(conn.writer, "{}", json!({ "command": ["observe_property", id + 1, name] }));
    }
    for line in conn.reader.lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str::<Value>(&line) {
            Ok(message) if message.get("event").is_some() => {
                let _ = app.emit("mpv", message);
            }
            _ => {}
        }
    }
    let _ = app.emit("mpv", json!({ "event": "engine-exit" }));
}

#[tauri::command]
async fn mpv(engine: State<'_, Engine>, command: Value) -> Result<Value, String> {
    engine.conn.lock().unwrap().request(command)
}

#[tauri::command]
async fn snapshot(engine: State<'_, Engine>) -> Result<Value, String> {
    let mut conn = engine.conn.lock().unwrap();
    let state: Map<String, Value> = OBSERVED
        .iter()
        .map(|name| {
            let value = conn.request(json!(["get_property", name])).unwrap_or(Value::Null);
            (name.to_string(), value)
        })
        .collect();
    Ok(state.into())
}

#[tauri::command]
fn initial_files() -> Vec<String> {
    std::env::args().skip(1).filter(|arg| !arg.starts_with("--")).collect()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            match Engine::start(app) {
                Ok(engine) => {
                    app.manage(engine);
                }
                Err(error) => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.hide();
                    }
                    let handle = app.handle().clone();
                    app.dialog()
                        .message(format!("{error}\n\nRun scripts/fetch-mpv.ps1 or install mpv."))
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
        .invoke_handler(tauri::generate_handler![mpv, snapshot, initial_files])
        .run(tauri::generate_context!())
        .expect("error while running Reel");
}

#[cfg(test)]
mod tests {
    use super::should_resume;

    #[test]
    fn resumes_only_long_media_stopped_midway() {
        assert!(should_resume(Some(600.0), Some(3600.0)));
        assert!(!should_resume(Some(4.0), Some(3600.0)), "barely started");
        assert!(!should_resume(Some(3595.0), Some(3600.0)), "credits reached");
        assert!(!should_resume(Some(30.0), Some(60.0)), "short clip");
        assert!(!should_resume(None, Some(3600.0)), "nothing loaded");
        assert!(!should_resume(Some(600.0), None), "live stream");
    }
}
