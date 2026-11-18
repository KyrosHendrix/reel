pub use reel_model::*;
use serde_json::{json, Value};
use std::path::PathBuf;

pub const OBSERVED: &[&str] = &[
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
pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "sup", "idx"];
const SPEEDS: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0];

pub trait Transport {
    fn request(&mut self, command: Value) -> Result<Value, String>;
}

pub struct Player<T> {
    pub transport: T,
    pub state: PlayerState,
    pub preferences: Preferences,
    revision: u64,
    preferences_path: PathBuf,
    migrated: bool,
    pub dirty: bool,
}

pub fn should_resume(position: Option<f64>, duration: Option<f64>) -> bool {
    matches!((position, duration), (Some(p), Some(d)) if d >= 120.0 && p >= 10.0 && p <= d - 10.0)
}

fn finite(value: f64) -> Result<f64, String> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err("Invalid numeric value".into())
    }
}

impl<T: Transport> Player<T> {
    pub fn new(transport: T, preferences_path: PathBuf) -> Self {
        let migrated = preferences_path.exists();
        let mut preferences = std::fs::read(&preferences_path)
            .ok()
            .and_then(|data| serde_json::from_slice::<Preferences>(&data).ok())
            .unwrap_or_default();
        if !preferences.subtitle_appearance.valid() {
            preferences.subtitle_appearance = SubtitleAppearance::default();
        }
        preferences.volume = if preferences.volume.is_finite() {
            preferences.volume.clamp(0.0, 150.0)
        } else {
            100.0
        };
        Self {
            transport,
            state: PlayerState::default(),
            preferences,
            revision: 0,
            preferences_path,
            migrated,
            dirty: false,
        }
    }

    pub fn view(&self) -> View {
        View {
            revision: self.revision,
            state: self.state.clone(),
            preferences: self.preferences.clone(),
        }
    }

    pub fn progress(&self, state_revision: u64) -> PlaybackProgress {
        PlaybackProgress {
            revision: self.revision,
            state_revision,
            time_pos: self.state.time_pos,
            demuxer_cache_time: self.state.demuxer_cache_time,
        }
    }

    /// Return the current state revision without building a `View` or cloning state.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn initialize(&mut self, files: Vec<String>) -> Result<(), String> {
        for name in OBSERVED {
            let value = self
                .transport
                .request(json!(["get_property", name]))
                .unwrap_or(Value::Null);
            self.state.apply(name, value);
        }
        self.set("volume", json!(self.preferences.volume))?;
        self.apply_appearance()?;
        if !files.is_empty() {
            self.dispatch(Action::OpenPaths {
                paths: files,
                append: false,
            })?;
        }
        Ok(())
    }

    pub fn migrate(&mut self, legacy: LegacyPreferences) -> Result<(), String> {
        if self.migrated {
            return Ok(());
        }
        if let Some(volume) = legacy
            .volume
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
        {
            self.preferences.volume = volume.clamp(0.0, 150.0);
        }
        if let Some(appearance) = legacy
            .subtitle_appearance
            .and_then(|v| serde_json::from_str::<SubtitleAppearance>(&v).ok())
            .filter(|v| v.valid())
        {
            self.preferences.subtitle_appearance = appearance;
        }
        self.preferences.remaining = legacy.remaining.as_deref() == Some("1");
        self.dirty = true;
        self.migrated = true;
        self.revision += 1;
        self.set("volume", json!(self.preferences.volume))?;
        self.apply_appearance()
    }

    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(parent) = self.preferences_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temporary = self.preferences_path.with_extension("json.tmp");
        std::fs::write(
            &temporary,
            serde_json::to_vec_pretty(&self.preferences).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, &self.preferences_path).map_err(|e| e.to_string())?;
        self.dirty = false;
        Ok(())
    }

    fn set(&mut self, name: &str, value: Value) -> Result<(), String> {
        self.transport
            .request(json!(["set_property", name, value]))?;
        self.state.apply(name, value);
        Ok(())
    }

    fn current_resume_eligibility(&mut self) -> Option<bool> {
        let position = self
            .transport
            .request(json!(["get_property", "time-pos"]))
            .ok()
            .and_then(|value| value.as_f64())?;
        let duration = self
            .transport
            .request(json!(["get_property", "duration"]))
            .ok()
            .and_then(|value| value.as_f64())?;
        Some(should_resume(Some(position), Some(duration)))
    }

    fn persist_resume_before_switch(&mut self) -> Result<(), String> {
        let Some(resume) = self.current_resume_eligibility() else {
            return Ok(());
        };
        let command = if resume {
            "write-watch-later-config"
        } else {
            "delete-watch-later-config"
        };
        self.transport.request(json!([command]))?;
        Ok(())
    }

    /// mpv marks the playing queue entry with `current`. A missing marker is
    /// treated as the first entry so we restart instead of requesting a
    /// predecessor that may not exist.
    fn on_first_queue_entry(&self) -> bool {
        self.state
            .playlist
            .iter()
            .position(|entry| entry.current == Some(true))
            .map_or(true, |index| index == 0)
    }

    fn queue_entry(&mut self, id: i64) -> Result<Option<(usize, bool)>, String> {
        let playlist = self
            .transport
            .request(json!(["get_property", "playlist"]))?;
        let entries = playlist.as_array().ok_or("Invalid mpv playlist")?;
        Ok(entries.iter().enumerate().find_map(|(index, entry)| {
            (entry["id"].as_i64() == Some(id)).then(|| (index, entry["current"] == true))
        }))
    }

    fn apply_appearance(&mut self) -> Result<(), String> {
        for (name, value) in self.preferences.subtitle_appearance.properties() {
            self.set(name, value)?;
        }
        Ok(())
    }

    pub fn event(&mut self, message: Value) -> Result<Option<String>, String> {
        match message["event"].as_str() {
            Some("property-change") => {
                if let Some(name) = message["name"].as_str().filter(|n| OBSERVED.contains(n)) {
                    self.state.apply(name, message["data"].clone());
                    if name == "volume" && message["data"].as_f64().is_some() {
                        self.preferences.volume = self.state.volume.clamp(0.0, 150.0);
                        self.dirty = true;
                    }
                    self.revision += 1;
                }
            }
            Some("file-loaded") => self.apply_appearance()?,
            Some("end-file") if message["reason"] == "error" => {
                return Ok(Some("This file cannot be played".into()))
            }
            Some("engine-exit") => {
                return Ok(Some("The playback engine stopped. Restart Reel.".into()))
            }
            _ => {}
        }
        Ok(None)
    }

    pub fn dispatch(&mut self, action: Action) -> Result<Option<String>, String> {
        let mut notice = None;
        match action {
            Action::OpenFiles { .. } => {
                return Err("File selection requires the native dialog".into())
            }
            Action::OpenPaths { paths, append } => {
                let (subtitles, media): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
                    path.rsplit('.').next().is_some_and(|ext| {
                        SUBTITLE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
                    })
                });
                if media.is_empty() {
                    for path in subtitles {
                        self.transport.request(json!(["sub-add", path, "select"]))?;
                    }
                } else {
                    if !append {
                        self.persist_resume_before_switch()?;
                    }
                    let subtitle_files = subtitles
                        .iter()
                        .map(|path| path.replace(';', r"\;"))
                        .collect::<Vec<_>>()
                        .join(";");
                    for (index, path) in media.iter().enumerate() {
                        let mode = if index == 0 && !append {
                            "replace"
                        } else {
                            "append-play"
                        };
                        let command = if index == 0 && !subtitle_files.is_empty() {
                            json!(["loadfile", path, mode, -1, {
                                "sub-files-add": subtitle_files,
                                "sid": "auto"
                            }])
                        } else {
                            json!(["loadfile", path, mode])
                        };
                        self.transport.request(command)?;
                    }
                    if !append {
                        self.set("pause", json!(false))?;
                    }
                }
            }
            Action::TogglePause if !self.state.idle_active => {
                if self.state.pause
                    && self.state.duration > 0.0
                    && self.state.time_pos >= self.state.duration - 0.25
                {
                    self.transport.request(json!(["seek", 0, "absolute"]))?;
                }
                self.set("pause", json!(!self.state.pause))?;
            }
            Action::SeekBy { delta } if !self.state.idle_active => {
                finite(delta)?;
                self.transport
                    .request(json!(["seek", delta, "relative+exact"]))?;
                self.state.time_pos = (self.state.time_pos + delta).clamp(0.0, self.state.duration);
                notice = Some(format!(
                    "{} / {}",
                    clock(self.state.time_pos),
                    clock(self.state.duration)
                ));
            }
            Action::Seek { fraction, exact } => {
                let percent = finite(fraction)?.clamp(0.0, 1.0) * 100.0;
                self.transport.request(json!([
                    "seek",
                    percent,
                    if exact {
                        "absolute-percent+exact"
                    } else {
                        "absolute-percent+keyframes"
                    }
                ]))?;
            }
            Action::Jump { fraction } if self.state.duration > 0.0 => {
                self.transport.request(json!([
                    "seek",
                    finite(fraction)?.clamp(0.0, 1.0) * 100.0,
                    "absolute-percent"
                ]))?;
            }
            Action::SetVolume { value } => self.volume(value)?,
            Action::ChangeVolume { delta } => {
                let value =
                    ((self.state.volume / 5.0).round() * 5.0 + finite(delta)?).clamp(0.0, 150.0);
                self.volume(value)?;
                notice = Some(format!("Volume {value}%"));
            }
            Action::ToggleMute => {
                notice = Some(if self.state.mute { "Unmuted" } else { "Muted" }.into());
                self.set("mute", json!(!self.state.mute))?;
            }
            Action::SetSpeed { value } => {
                self.speed(value)?;
                notice = Some(format!("{value}×"));
            }
            Action::StepSpeed { direction } => {
                let next = if direction > 0 {
                    SPEEDS.iter().find(|v| **v > self.state.speed + 0.001)
                } else {
                    SPEEDS.iter().rev().find(|v| **v < self.state.speed - 0.001)
                }
                .copied();
                if let Some(value) = next {
                    self.speed(value)?;
                    notice = Some(format!("{value}×"));
                }
            }
            Action::Previous => {
                let restart = self.state.time_pos > 3.0
                    || self.state.playlist.len() < 2
                    || (self.on_first_queue_entry() && !repeats(&self.state.loop_playlist));
                if restart {
                    self.transport.request(json!(["seek", 0, "absolute"]))?;
                } else {
                    self.persist_resume_before_switch()?;
                    self.transport.request(json!(["playlist-prev"]))?;
                }
            }
            Action::Next => {
                self.persist_resume_before_switch()?;
                self.transport.request(json!(["playlist-next"]))?;
            }
            Action::CycleRepeat => {
                let all = repeats(&self.state.loop_playlist);
                let one = repeats(&self.state.loop_file);
                self.set("loop-file", json!(if all { "inf" } else { "no" }))?;
                self.set(
                    "loop-playlist",
                    json!(if !all && !one { "inf" } else { "no" }),
                )?;
            }
            Action::CycleTrack { track_type } => {
                let tracks: Vec<_> = self
                    .state
                    .track_list
                    .iter()
                    .filter(|t| t.track_type == track_type)
                    .cloned()
                    .collect();
                let label = if track_type == TrackType::Sub {
                    "subtitle"
                } else {
                    "audio"
                };
                if tracks.is_empty() {
                    notice = Some(format!("No {label} tracks"));
                } else {
                    let key = track_property(track_type)?;
                    self.transport.request(json!(["cycle", key]))?;
                    let id = self.transport.request(json!(["get_property", key]))?;
                    notice = Some(
                        tracks
                            .iter()
                            .find(|t| Some(t.id) == id.as_i64())
                            .map(|t| {
                                t.title
                                    .clone()
                                    .or_else(|| t.lang.clone())
                                    .unwrap_or_else(|| format!("Track {}", t.id))
                            })
                            .unwrap_or_else(|| "Off".into()),
                    );
                }
            }
            Action::SelectTrack { track_type, id } => self.set(
                track_property(track_type)?,
                id.map_or(json!("no"), |v| json!(v)),
            )?,
            Action::SelectQueue { id } => {
                if let Some((index, is_current)) = self.queue_entry(id)? {
                    if !is_current {
                        self.persist_resume_before_switch()?;
                    }
                    self.set("playlist-pos", json!(index))?;
                }
            }
            Action::RemoveQueue { id } => {
                if let Some((index, is_current)) = self.queue_entry(id)? {
                    if is_current {
                        self.persist_resume_before_switch()?;
                    }
                    self.transport.request(json!(["playlist-remove", index]))?;
                }
            }
            Action::FrameStep { backwards } => {
                self.transport.request(json!([if backwards {
                    "frame-back-step"
                } else {
                    "frame-step"
                }]))?;
            }
            Action::ShiftSubtitles { delta } => {
                let previous = self
                    .transport
                    .request(json!(["get_property", "sub-delay"]))?
                    .as_f64()
                    .unwrap_or(0.0);
                let delay = ((previous + finite(delta)?) * 10.0).round() / 10.0;
                self.set("sub-delay", json!(delay))?;
                notice = Some(format!(
                    "Subtitle delay {}{delay:.1}s",
                    if delay > 0.0 { "+" } else { "" }
                ));
            }
            Action::Screenshot if !self.state.idle_active => {
                self.transport.request(json!(["screenshot"]))?;
                notice = Some("Screenshot saved to Pictures".into());
            }
            Action::SetSubtitleAppearance { value } => {
                if !value.valid() {
                    return Err("Invalid subtitle appearance".into());
                }
                for (name, property) in value.properties() {
                    self.set(name, property)?;
                }
                self.preferences.subtitle_appearance = value;
                self.dirty = true;
            }
            Action::SetSubtitleMargin { value } => self.set(
                "sub-margin-y",
                json!(finite(value)?.max(0.0).round() as i64),
            )?,
            Action::ToggleRemaining => {
                self.preferences.remaining = !self.preferences.remaining;
                self.dirty = true;
            }
            _ => {}
        }
        self.revision += 1;
        Ok(notice)
    }

    fn volume(&mut self, value: f64) -> Result<(), String> {
        let volume = finite(value)?.round().clamp(0.0, 150.0);
        if self.state.mute {
            self.set("mute", json!(false))?;
        }
        self.set("volume", json!(volume))?;
        self.preferences.volume = volume;
        self.dirty = true;
        Ok(())
    }

    fn speed(&mut self, value: f64) -> Result<(), String> {
        if finite(value)? <= 0.0 {
            return Err("Invalid playback speed".into());
        }
        self.set("speed", json!(value))
    }

    pub fn shutdown(&mut self) {
        let resume = self.current_resume_eligibility();
        if resume == Some(false) {
            let _ = self.transport.request(json!(["delete-watch-later-config"]));
        }
        let command = if resume == Some(true) {
            "quit-watch-later"
        } else {
            "quit"
        };
        let _ = self.transport.request(json!([command]));
    }
}

fn track_property(track_type: TrackType) -> Result<&'static str, String> {
    match track_type {
        TrackType::Sub => Ok("sid"),
        TrackType::Audio => Ok("aid"),
        TrackType::Video => Err("Cannot change the video track".into()),
    }
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
