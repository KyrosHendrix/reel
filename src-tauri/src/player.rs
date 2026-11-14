use serde::{Deserialize, Serialize};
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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitleAppearance {
    pub font: String,
    pub size: f64,
    pub color: String,
    pub outline_color: String,
    pub outline_size: f64,
    pub position: f64,
}

impl Default for SubtitleAppearance {
    fn default() -> Self {
        Self {
            font: "Segoe UI Semibold".into(),
            size: 42.0,
            color: "#FFFFFF".into(),
            outline_color: "#000000".into(),
            outline_size: 2.0,
            position: 100.0,
        }
    }
}

impl SubtitleAppearance {
    fn valid(&self) -> bool {
        let colors = ["#FFFFFF", "#FFE066", "#A3E635", "#000000"];
        ["Segoe UI Semibold", "Arial", "Consolas"].contains(&self.font.as_str())
            && colors.contains(&self.color.as_str())
            && colors.contains(&self.outline_color.as_str())
            && (18.0..=72.0).contains(&self.size)
            && (0.0..=6.0).contains(&self.outline_size)
            && (0.0..=100.0).contains(&self.position)
    }

    fn properties(&self) -> [(&'static str, Value); 6] {
        [
            ("sub-font", json!(self.font)),
            ("sub-font-size", json!(self.size)),
            ("sub-color", json!(self.color)),
            ("sub-border-color", json!(self.outline_color)),
            ("sub-border-size", json!(self.outline_size)),
            ("sub-pos", json!(self.position)),
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub volume: f64,
    pub remaining: bool,
    pub subtitle_appearance: SubtitleAppearance,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            volume: 100.0,
            remaining: false,
            subtitle_appearance: SubtitleAppearance::default(),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyPreferences {
    pub volume: Option<String>,
    pub remaining: Option<String>,
    pub subtitle_appearance: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub id: i64,
    #[serde(rename = "type")]
    pub track_type: TrackType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TrackType {
    Audio,
    Video,
    Sub,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chapter {
    pub time: f64,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueueEntry {
    pub id: i64,
    pub filename: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VideoParams {
    pub dw: f64,
    pub dh: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PlayerState {
    pub path: Option<String>,
    pub media_title: String,
    pub duration: f64,
    pub time_pos: f64,
    pub demuxer_cache_time: f64,
    pub pause: bool,
    pub idle_active: bool,
    pub volume: f64,
    pub mute: bool,
    pub speed: f64,
    pub track_list: Vec<Track>,
    pub chapter_list: Vec<Chapter>,
    pub playlist: Vec<QueueEntry>,
    pub loop_file: Value,
    pub loop_playlist: Value,
    pub seeking: bool,
    pub paused_for_cache: bool,
    pub video_params: Option<VideoParams>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            path: None,
            media_title: String::new(),
            duration: 0.0,
            time_pos: 0.0,
            demuxer_cache_time: 0.0,
            pause: true,
            idle_active: true,
            volume: 100.0,
            mute: false,
            speed: 1.0,
            track_list: vec![],
            chapter_list: vec![],
            playlist: vec![],
            loop_file: json!("no"),
            loop_playlist: json!("no"),
            seeking: false,
            paused_for_cache: false,
            video_params: None,
        }
    }
}

impl PlayerState {
    fn apply(&mut self, name: &str, value: Value) {
        let defaults = Self::default();
        macro_rules! set {
            ($field:ident) => {
                self.$field = serde_json::from_value(value).unwrap_or(defaults.$field)
            };
        }
        match name {
            "path" => set!(path),
            "media-title" => set!(media_title),
            "duration" => self.duration = value.as_f64().filter(|v| *v >= 0.0).unwrap_or(0.0),
            "time-pos" => self.time_pos = value.as_f64().filter(|v| *v >= 0.0).unwrap_or(0.0),
            "demuxer-cache-time" => {
                self.demuxer_cache_time = value.as_f64().filter(|v| *v >= 0.0).unwrap_or(0.0)
            }
            "pause" => set!(pause),
            "idle-active" => set!(idle_active),
            "volume" => set!(volume),
            "mute" => set!(mute),
            "speed" => self.speed = value.as_f64().filter(|v| *v > 0.0).unwrap_or(1.0),
            "track-list" => set!(track_list),
            "chapter-list" => set!(chapter_list),
            "playlist" => set!(playlist),
            "seeking" => set!(seeking),
            "paused-for-cache" => set!(paused_for_cache),
            "loop-file" | "loop-playlist" => {
                let value = if value.is_string() || value.is_boolean() || value.is_number() {
                    value
                } else {
                    json!("no")
                };
                if name == "loop-file" {
                    self.loop_file = value
                } else {
                    self.loop_playlist = value
                }
            }
            "video-params" => {
                self.video_params = serde_json::from_value::<VideoParams>(value)
                    .ok()
                    .filter(|p| p.dw > 0.0 && p.dh > 0.0)
            }
            _ => {}
        }
    }
}

#[derive(Clone, Serialize)]
pub struct View {
    pub revision: u64,
    pub state: PlayerState,
    pub preferences: Preferences,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    OpenFiles {
        append: bool,
        subtitles: bool,
    },
    OpenPaths {
        paths: Vec<String>,
        append: bool,
    },
    TogglePause,
    SeekBy {
        delta: f64,
    },
    Seek {
        fraction: f64,
        exact: bool,
    },
    Jump {
        fraction: f64,
    },
    SetVolume {
        value: f64,
    },
    ChangeVolume {
        delta: f64,
    },
    SetSpeed {
        value: f64,
    },
    StepSpeed {
        direction: i32,
    },
    ToggleMute,
    Previous,
    Next,
    CycleRepeat,
    CycleTrack {
        track_type: TrackType,
    },
    SelectTrack {
        track_type: TrackType,
        id: Option<i64>,
    },
    SelectQueue {
        index: usize,
    },
    RemoveQueue {
        index: usize,
    },
    FrameStep {
        backwards: bool,
    },
    ShiftSubtitles {
        delta: f64,
    },
    Screenshot,
    SetSubtitleAppearance {
        value: SubtitleAppearance,
    },
    SetSubtitleMargin {
        value: f64,
    },
    ToggleRemaining,
}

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

fn repeats(value: &Value) -> bool {
    match value {
        Value::String(v) => !v.is_empty() && v != "no",
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|v| v != 0.0),
        _ => false,
    }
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
        self.save()?;
        self.migrated = true;
        self.set("volume", json!(self.preferences.volume))?;
        self.apply_appearance()?;
        self.revision += 1;
        Ok(())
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
                if !media.is_empty() {
                    if !append
                        && should_resume(Some(self.state.time_pos), Some(self.state.duration))
                    {
                        self.transport
                            .request(json!(["write-watch-later-config"]))?;
                    }
                    for (index, path) in media.iter().enumerate() {
                        self.transport.request(json!([
                            "loadfile",
                            path,
                            if index == 0 && !append {
                                "replace"
                            } else {
                                "append-play"
                            }
                        ]))?;
                    }
                    if !append {
                        self.set("pause", json!(false))?;
                    }
                }
                for path in subtitles {
                    self.transport.request(json!(["sub-add", path, "select"]))?;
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
                self.transport.request(
                    if self.state.time_pos > 3.0 || self.state.playlist.len() < 2 {
                        json!(["seek", 0, "absolute"])
                    } else {
                        json!(["playlist-prev"])
                    },
                )?;
            }
            Action::Next => {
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
            Action::SelectQueue { index } => {
                if index < self.state.playlist.len() {
                    self.set("playlist-pos", json!(index))?;
                }
            }
            Action::RemoveQueue { index } => {
                if index < self.state.playlist.len() {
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
        self.set("mute", json!(false))?;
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
        let position = self
            .transport
            .request(json!(["get_property", "time-pos"]))
            .ok()
            .and_then(|v| v.as_f64());
        let duration = self
            .transport
            .request(json!(["get_property", "duration"]))
            .ok()
            .and_then(|v| v.as_f64());
        let resume = should_resume(position, duration);
        if !resume {
            let _ = self.transport.request(json!(["delete-watch-later-config"]));
        }
        let _ = self
            .transport
            .request(json!([if resume { "quit-watch-later" } else { "quit" }]));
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
