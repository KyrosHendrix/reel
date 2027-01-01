use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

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
            font: Self::ARIAL_BOLD.into(),
            size: 42.0,
            color: "#FFFFFF".into(),
            outline_color: "#000000".into(),
            outline_size: 0.0,
            position: 100.0,
        }
    }
}

impl SubtitleAppearance {
    const ARIAL_BOLD: &str = "Arial Bold";
    pub const FONTS: [&str; 3] = [Self::ARIAL_BOLD, "Segoe UI Semibold", "Arial"];

    pub fn valid(&self) -> bool {
        let colors = ["#FFFFFF", "#FFE066", "#A3E635", "#000000"];
        Self::FONTS.contains(&self.font.as_str())
            && colors.contains(&self.color.as_str())
            && colors.contains(&self.outline_color.as_str())
            && (18.0..=72.0).contains(&self.size)
            && (0.0..=6.0).contains(&self.outline_size)
            && (0.0..=100.0).contains(&self.position)
    }

    pub fn properties(&self) -> [(&'static str, Value); 9] {
        let bold = self.font == Self::ARIAL_BOLD;
        let family = if bold { "Arial" } else { &self.font };
        let (outline_color, outline_size, shadow_offset, blur) = if self.outline_size == 0.0 {
            ("#00000000", 1.0, 2.0, 2.5)
        } else {
            (self.outline_color.as_str(), self.outline_size, 0.0, 0.0)
        };
        [
            ("sub-font", json!(family)),
            ("sub-bold", json!(bold)),
            ("sub-font-size", json!(self.size)),
            ("sub-color", json!(self.color)),
            ("sub-border-color", json!(outline_color)),
            ("sub-border-size", json!(outline_size)),
            ("sub-shadow-offset", json!(shadow_offset)),
            ("sub-blur", json!(blur)),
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

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyPreferences {
    pub volume: Option<String>,
    pub remaining: Option<String>,
    pub subtitle_appearance: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Chapter {
    pub time: f64,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueueEntry {
    pub id: i64,
    pub filename: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct VideoParams {
    pub dw: f64,
    pub dh: f64,
    #[serde(default)]
    pub rotate: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub struct PlayerState {
    pub path: Option<String>,
    pub media_title: String,
    pub duration: f64,
    pub time_pos: f64,
    pub demuxer_cache_time: f64,
    pub pause: bool,
    #[serde(default)]
    pub eof_reached: bool,
    pub idle_active: bool,
    pub volume: f64,
    pub mute: bool,
    pub speed: f64,
    pub track_list: Vec<Track>,
    pub chapter_list: Vec<Chapter>,
    pub playlist: Arc<[QueueEntry]>,
    pub loop_file: Value,
    pub loop_playlist: Value,
    pub seeking: bool,
    pub paused_for_cache: bool,
    pub video_params: Option<VideoParams>,
    #[serde(default)]
    pub vo_configured: bool,
    pub audio_delay: f64,
    pub sub_delay: f64,
    pub panscan: f64,
    pub video_aspect_override: Value,
    pub video_rotate: i32,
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
            eof_reached: false,
            idle_active: true,
            volume: 100.0,
            mute: false,
            speed: 1.0,
            track_list: vec![],
            chapter_list: vec![],
            playlist: Arc::default(),
            loop_file: json!("no"),
            loop_playlist: json!("no"),
            seeking: false,
            paused_for_cache: false,
            video_params: None,
            vo_configured: false,
            audio_delay: 0.0,
            sub_delay: 0.0,
            panscan: 0.0,
            video_aspect_override: json!("no"),
            video_rotate: 0,
        }
    }
}

impl PlayerState {
    pub fn recorded_aspect(&self) -> Option<f64> {
        let params = self.video_params.as_ref()?;
        let recorded = params.rotate - i64::from(self.video_rotate);
        Some(if recorded.rem_euclid(180) == 90 {
            params.dh / params.dw
        } else {
            params.dw / params.dh
        })
    }

    pub fn apply(&mut self, name: &str, value: Value) -> bool {
        let defaults = Self::default();
        macro_rules! replace {
            ($field:ident, $next:expr) => {{
                let next = $next;
                let changed = self.$field != next;
                self.$field = next;
                changed
            }};
        }
        macro_rules! set {
            ($field:ident) => {
                replace!(
                    $field,
                    serde_json::from_value(value).unwrap_or(defaults.$field)
                )
            };
        }
        let seconds = |value: Value| value.as_f64().filter(|v| *v >= 0.0).unwrap_or(0.0);
        let repeat = |value: Value| {
            if value.is_string() || value.is_boolean() || value.is_number() {
                value
            } else {
                json!("no")
            }
        };
        match name {
            "path" => set!(path),
            "media-title" => set!(media_title),
            "duration" => replace!(duration, seconds(value)),
            "time-pos" => replace!(time_pos, seconds(value)),
            "demuxer-cache-time" => replace!(demuxer_cache_time, seconds(value)),
            "pause" => set!(pause),
            "eof-reached" => set!(eof_reached),
            "idle-active" => set!(idle_active),
            "volume" => set!(volume),
            "mute" => set!(mute),
            "speed" => replace!(
                speed,
                value
                    .as_f64()
                    .filter(|v| *v > 0.0)
                    .unwrap_or(defaults.speed)
            ),
            "track-list" => set!(track_list),
            "chapter-list" => set!(chapter_list),
            "playlist" => set!(playlist),
            "seeking" => set!(seeking),
            "paused-for-cache" => set!(paused_for_cache),
            "vo-configured" => set!(vo_configured),
            "audio-delay" => set!(audio_delay),
            "sub-delay" => set!(sub_delay),
            "panscan" => set!(panscan),
            "video-aspect-override" => replace!(
                video_aspect_override,
                if value.is_null() {
                    defaults.video_aspect_override
                } else {
                    value
                }
            ),
            "video-rotate" => set!(video_rotate),
            "loop-file" => replace!(loop_file, repeat(value)),
            "loop-playlist" => replace!(loop_playlist, repeat(value)),
            "video-params" => replace!(
                video_params,
                serde_json::from_value::<VideoParams>(value)
                    .ok()
                    .filter(|p| p.dw > 0.0 && p.dh > 0.0)
            ),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DelayTrack {
    Audio,
    Subtitle,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Adjustment {
    Decrease,
    Increase,
    Reset,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AspectRatio {
    Original,
    Square,
    Standard,
    Widescreen,
    Ultrawide,
}

impl AspectRatio {
    pub fn ratio(self) -> Option<f64> {
        match self {
            Self::Original => None,
            Self::Square => Some(1.0),
            Self::Standard => Some(4.0 / 3.0),
            Self::Widescreen => Some(16.0 / 9.0),
            Self::Ultrawide => Some(21.0 / 9.0),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct View {
    pub revision: u64,
    #[serde(default)]
    pub queue_revision: u64,
    #[serde(default)]
    pub queue_omitted: bool,
    pub state: PlayerState,
    pub preferences: Preferences,
    pub saved_playlists: Arc<[String]>,
    #[serde(default)]
    pub intro_range: Option<IntroRange>,
    #[serde(default)]
    pub detected_intro: Option<IntroRange>,
    #[serde(default)]
    pub credits_start: Option<f64>,
    #[serde(default)]
    pub no_intro: Option<NoIntroReason>,
}

impl View {
    pub fn without_queue(&self) -> Self {
        Self {
            queue_omitted: true,
            state: PlayerState {
                playlist: Arc::default(),
                ..self.state.clone()
            },
            ..self.clone()
        }
    }

    pub fn restore_queue(&mut self, known: &View) -> bool {
        if !self.queue_omitted {
            return true;
        }
        if self.queue_revision != known.queue_revision {
            return false;
        }
        self.state.playlist = known.state.playlist.clone();
        self.queue_omitted = false;
        true
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoIntroReason {
    Checking,
    NotLocal,
    Unreadable,
    NotEpisode,
    NothingToCompare,
    NoSharedAudio,
    NotLearned,
    Ignored,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct IntroRange {
    pub start: f64,
    pub end: f64,
}

impl IntroRange {
    pub fn valid_for(self, duration: f64) -> bool {
        duration.is_finite() && self.start >= 0.0 && self.start < self.end && self.end < duration
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PlaybackProgress {
    pub revision: u64,
    pub state_revision: u64,
    pub time_pos: f64,
    pub demuxer_cache_time: f64,
}

impl PlaybackProgress {
    pub fn apply_to(self, view: &mut View) -> bool {
        if self.state_revision != view.revision || self.revision <= view.revision {
            return false;
        }
        view.state.time_pos = self.time_pos;
        view.state.demuxer_cache_time = self.demuxer_cache_time;
        true
    }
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
        id: i64,
    },
    RemoveQueue {
        id: i64,
    },
    MoveQueue {
        id: i64,
        before: Option<i64>,
    },
    RefreshPlaylists,
    SavePlaylist {
        name: String,
    },
    OpenPlaylist {
        name: String,
    },
    RemovePlaylist {
        name: String,
    },
    ExportPlaylist {
        name: Option<String>,
    },
    FrameStep {
        backwards: bool,
    },
    ShiftSubtitles {
        delta: f64,
    },
    AdjustDelay {
        track: DelayTrack,
        adjustment: Adjustment,
    },
    SetFill {
        fill: bool,
    },
    SetAspectRatio {
        ratio: AspectRatio,
    },
    RotateVideo {
        reset: bool,
    },
    SaveIntro {
        path: String,
        range: IntroRange,
    },
    ClearIntro {
        path: String,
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

pub fn repeats(value: &Value) -> bool {
    match value {
        Value::String(v) => !v.is_empty() && v != "no",
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|v| v != 0.0),
        _ => false,
    }
}
