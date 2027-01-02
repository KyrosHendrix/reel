use markers::{edit_store, later_episodes, learned::forget_rejected, Markers};
use queue::{lock_for_update, read_json_or_default, write_json, QueueStore};
pub use reel_model::*;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const OBSERVED: &[&str] = &[
    "path",
    "media-title",
    "duration",
    "time-pos",
    "pause",
    "eof-reached",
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
    "vo-configured",
    "audio-delay",
    "sub-delay",
    "panscan",
    "video-aspect-override",
    "video-rotate",
];
pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "sup", "idx"];
const SPEEDS: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0];

pub trait Transport {
    fn request(&mut self, command: Value) -> Result<Value, String>;

    fn request_all(&mut self, commands: Vec<Value>) -> Vec<Result<Value, String>> {
        commands
            .into_iter()
            .map(|command| self.request(command))
            .collect()
    }
}

struct EarlySeeks {
    entry: i64,
    seeks: Vec<(Value, &'static str)>,
}

pub struct Player<T> {
    pub transport: T,
    pub state: PlayerState,
    pub preferences: Preferences,
    revision: u64,
    preferences_path: PathBuf,
    intro_ranges: BTreeMap<String, IntroRange>,
    markers: Option<(String, Markers)>,
    queue: QueueStore,
    early_seeks: Option<EarlySeeks>,
    paused_by_person: bool,
    migrated: bool,
    pub dirty: bool,
    pub intro_changed: bool,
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

fn restore_appearance(mut appearance: SubtitleAppearance) -> Option<SubtitleAppearance> {
    if appearance.font == "Consolas" {
        appearance.font = SubtitleAppearance::default().font;
    }
    appearance.valid().then_some(appearance)
}

impl<T: Transport> Player<T> {
    pub fn new(transport: T, preferences_path: PathBuf) -> Self {
        let migrated = preferences_path.exists();
        let mut preferences = std::fs::read(&preferences_path)
            .ok()
            .and_then(|data| serde_json::from_slice::<Preferences>(&data).ok())
            .unwrap_or_default();
        preferences.subtitle_appearance =
            restore_appearance(preferences.subtitle_appearance).unwrap_or_default();
        preferences.volume = if preferences.volume.is_finite() {
            preferences.volume.clamp(0.0, 150.0)
        } else {
            100.0
        };
        let queue = QueueStore::read(preferences_path.with_file_name("queue.json"));
        let intro_ranges =
            read_json_or_default(&preferences_path.with_file_name("intro-ranges.json"))
                .unwrap_or_default();
        Self {
            transport,
            state: PlayerState::default(),
            preferences,
            revision: 0,
            preferences_path,
            intro_ranges,
            markers: None,
            queue,
            early_seeks: None,
            paused_by_person: false,
            migrated,
            dirty: false,
            intro_changed: false,
        }
    }

    pub fn view(&self) -> View {
        View {
            revision: self.revision,
            queue_revision: 0,
            queue_omitted: false,
            state: self.state.clone(),
            preferences: self.preferences.clone(),
            saved_playlists: self.queue.names.clone(),
            intro_range: self
                .state
                .path
                .as_ref()
                .and_then(|path| self.intro_ranges.get(path))
                .copied()
                .filter(|range| !self.state.idle_active && range.valid_for(self.state.duration)),
            detected_intro: self
                .current_markers()
                .filter(|markers| !markers.intro_dismissed)
                .and_then(|markers| markers.intro)
                .filter(|range| range.valid_for(self.state.duration)),
            credits_start: self
                .current_markers()
                .and_then(|markers| markers.credits)
                .filter(|start| *start > 0.0 && *start < self.state.duration),
            no_intro: self.no_intro_reason(),
        }
    }

    fn no_intro_reason(&self) -> Option<NoIntroReason> {
        if self.state.idle_active || self.state.path.is_none() {
            return None;
        }
        match self.current_markers() {
            None => Some(NoIntroReason::Checking),
            Some(markers) if markers.intro_dismissed => Some(NoIntroReason::Ignored),
            Some(markers) => markers.no_intro.filter(|_| markers.intro.is_none()),
        }
    }

    fn current_markers(&self) -> Option<&Markers> {
        let (media, markers) = self.markers.as_ref()?;
        (!self.state.idle_active && self.state.path.as_ref() == Some(media)).then_some(markers)
    }

    pub fn set_markers(&mut self, media: String, markers: Markers) {
        if self.state.path.as_ref() == Some(&media)
            && self.markers.as_ref() != Some(&(media.clone(), markers.clone()))
        {
            self.markers = Some((media, markers));
            self.revision += 1;
        }
    }

    fn ignore_detected_intro(&mut self, media: String) -> Result<(), String> {
        if self.state.idle_active || self.state.path.as_deref() != Some(media.as_str()) {
            return Err("The current video changed".into());
        }
        let Some((known, markers)) = self.markers.as_mut().filter(|(known, _)| *known == media)
        else {
            return Err("The current video changed".into());
        };
        forget_rejected(
            &self.preferences_path.with_file_name("intro-prints.json"),
            known,
            markers.matched.as_deref(),
        )?;
        edit_store(
            &self.preferences_path.with_file_name("markers.json"),
            |entries| {
                let displayed = Markers {
                    version: 0,
                    ..markers.clone()
                };
                let entry = entries
                    .entry(known.clone())
                    .or_insert_with(|| displayed.clone());
                if (entry.size, entry.modified) != (markers.size, markers.modified) {
                    *entry = displayed;
                }
                entry.intro_dismissed = true;
            },
        )?;
        markers.intro_dismissed = true;
        self.intro_changed = true;
        Ok(())
    }

    pub fn progress(&self, state_revision: u64) -> PlaybackProgress {
        PlaybackProgress {
            revision: self.revision,
            state_revision,
            time_pos: self.state.time_pos,
            demuxer_cache_time: self.state.demuxer_cache_time,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn initialize(&mut self, files: Vec<String>) -> Result<(), String> {
        let reads = OBSERVED
            .iter()
            .map(|name| json!(["get_property", name]))
            .collect();
        for (name, value) in OBSERVED.iter().zip(self.transport.request_all(reads)) {
            self.state.apply(name, value.unwrap_or(Value::Null));
        }
        self.set("volume", json!(self.preferences.volume))?;
        self.apply_appearance()?;
        let _ = self.transport.request(json!([
            "set_property",
            "directory-filter-types",
            "video,audio"
        ]));
        if files.is_empty() {
            self.restore_queue()?;
        } else {
            self.queue.protect_saved();
            self.dispatch(Action::OpenPaths {
                paths: files,
                append: false,
            })?;
        }
        Ok(())
    }

    pub fn show_video(&mut self) -> Result<(), String> {
        self.set("force-window", json!("yes"))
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
            .and_then(restore_appearance)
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
        let preferences = self.save_preferences();
        let queue = self.save_queue();
        preferences.and(queue)
    }

    fn save_preferences(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        write_json(&self.preferences_path, &self.preferences)?;
        self.dirty = false;
        Ok(())
    }

    fn update_intro_range(
        &mut self,
        media: String,
        range: Option<IntroRange>,
    ) -> Result<(), String> {
        if self.state.idle_active || self.state.path.as_deref() != Some(media.as_str()) {
            return Err("The current video changed".into());
        }
        if range.is_some_and(|range| !range.valid_for(self.state.duration)) {
            return Err("The intro must end after its start and before the video ends".into());
        }
        let path = self.preferences_path.with_file_name("intro-ranges.json");
        let _lock = lock_for_update(&path)?;
        let mut ranges: BTreeMap<String, IntroRange> = read_json_or_default(&path)?;
        if let Some(range) = range {
            ranges.insert(media, range);
        } else {
            ranges.remove(&media);
        }
        write_json(&path, &ranges)?;
        self.intro_ranges = ranges;
        self.intro_changed = true;
        Ok(())
    }

    fn set(&mut self, name: &str, value: Value) -> Result<(), String> {
        self.transport
            .request(json!(["set_property", name, value]))?;
        if name == "pause" {
            self.paused_by_person = value == true;
        }
        self.state.apply(name, value);
        Ok(())
    }

    fn refresh(&mut self, names: &[&str]) {
        let commands = names
            .iter()
            .map(|name| json!(["get_property", name]))
            .collect();
        for (name, value) in names.iter().zip(self.transport.request_all(commands)) {
            match value {
                Ok(Value::Null) => {}
                Ok(value) => {
                    self.state.apply(name, value);
                }
                Err(_) if matches!(*name, "time-pos" | "duration" | "eof-reached") => {
                    self.state.apply(name, Value::Null);
                }
                Err(_) => {}
            }
        }
    }

    fn seek(&mut self, amount: Value, mode: &str) -> Result<bool, String> {
        let target = if mode.starts_with("absolute-percent") {
            let percent = amount.as_f64().filter(|_| self.state.duration > 0.0);
            percent.map(|percent| self.state.duration * percent / 100.0)
        } else if mode == "absolute" {
            amount.as_f64()
        } else {
            None
        };
        let backwards = match target {
            Some(target) => target < self.state.time_pos,
            None => amount.as_f64().is_some_and(|delta| delta < 0.0),
        };
        let sought = self.transport.request(json!(["seek", amount, mode]));
        match sought {
            Ok(_) => {
                if backwards {
                    self.state.eof_reached = false;
                }
                self.state.time_pos = target.unwrap_or(self.state.time_pos);
                Ok(true)
            }
            Err(error) => match self
                .transport
                .request(json!(["get_property", "idle-active"]))
            {
                Ok(_) => Ok(false),
                Err(_) => Err(error),
            },
        }
    }

    fn current_index(&mut self) -> Result<Option<u64>, String> {
        let index = self
            .transport
            .request(json!(["get_property", "playlist-current-pos"]))?;
        Ok(index.as_u64())
    }

    fn current_entry(&mut self) -> Option<i64> {
        let index = self.current_index().ok()??;
        self.transport
            .request(json!(["get_property", format!("playlist/{index}/id")]))
            .ok()?
            .as_i64()
    }

    fn seek_when_ready(&mut self, amount: Value, mode: &'static str) -> Result<bool, String> {
        if self.early_seeks.is_none() && self.seek(amount.clone(), mode)? {
            return Ok(true);
        }
        let Some(entry) = self.current_entry() else {
            self.early_seeks = None;
            return Ok(false);
        };
        let mut seeks = self
            .early_seeks
            .take()
            .filter(|early| early.entry == entry && mode.starts_with("relative"))
            .map(|early| early.seeks)
            .unwrap_or_default();
        seeks.push((amount, mode));
        self.early_seeks = Some(EarlySeeks { entry, seeks });
        self.run_early_seeks()
    }

    fn run_early_seeks(&mut self) -> Result<bool, String> {
        let Some(early) = self.early_seeks.take() else {
            return Ok(true);
        };
        if self.current_entry() != Some(early.entry) {
            return Ok(false);
        }
        for (index, (amount, mode)) in early.seeks.iter().enumerate() {
            if !self.seek(amount.clone(), mode)? {
                self.early_seeks = Some(EarlySeeks {
                    entry: early.entry,
                    seeks: early.seeks[index..].to_vec(),
                });
                return Ok(false);
            }
        }
        Ok(true)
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

    fn only_audio(&self) -> bool {
        let tracks = &self.state.track_list;
        !tracks.is_empty()
            && !tracks
                .iter()
                .any(|track| track.track_type == TrackType::Video)
    }

    fn paused_by_the_end(&mut self) -> bool {
        !self.paused_by_person
            && (self.state.idle_active
                || self
                    .transport
                    .request(json!(["get_property", "eof-reached"]))
                    .is_ok_and(|ended| ended == true))
    }

    fn on_first_queue_entry(&self) -> bool {
        self.state
            .playlist
            .iter()
            .position(|entry| entry.current == Some(true))
            .is_none_or(|index| index == 0)
    }

    fn on_last_queue_entry(&mut self) -> Result<bool, String> {
        let Some(index) = self.current_index()? else {
            return Ok(false);
        };
        let count = self
            .transport
            .request(json!(["get_property", "playlist-count"]))?;
        Ok(count.as_u64() == Some(index + 1))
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
                    let changed = self.state.apply(name, message["data"].clone());
                    if name == "playlist" && message["data"].is_array() {
                        self.queue.observe_change();
                    }
                    if name == "volume" && message["data"].as_f64().is_some() {
                        let volume = self.state.volume.clamp(0.0, 150.0);
                        if self.preferences.volume != volume {
                            self.preferences.volume = volume;
                            self.dirty = true;
                        }
                    }
                    if changed {
                        self.revision += 1;
                    }
                }
            }
            Some("start-file") => self.queue.start_file(message["playlist_entry_id"].as_i64()),
            Some("file-loaded") => {
                self.queue.file_loaded();
                self.apply_appearance()?;
            }
            Some("playback-restart") => {
                let _ = self.run_early_seeks();
            }
            Some("end-file") => {
                let ended = message["playlist_entry_id"].as_i64();
                self.early_seeks.take_if(|early| Some(early.entry) == ended);
                self.queue.follow_redirect(&message);
                if message["reason"] == "error" {
                    return Ok(Some("This file cannot be played".into()));
                }
            }
            Some("engine-exit") => {
                return Ok(Some("The playback engine stopped. Restart Reel.".into()))
            }
            _ => {}
        }
        Ok(None)
    }

    pub fn dispatch(&mut self, action: Action) -> Result<Option<String>, String> {
        let result = self.perform(action);
        self.revision += 1;
        result
    }

    fn perform(&mut self, action: Action) -> Result<Option<String>, String> {
        let mut notice = None;
        match action {
            Action::OpenFiles { .. } => {
                return Err("File selection requires the native dialog".into())
            }
            Action::OpenPaths { paths, append } => {
                let (subtitles, mut media): (Vec<_>, Vec<_>) =
                    paths.into_iter().partition(|path| {
                        path.rsplit('.').next().is_some_and(|ext| {
                            SUBTITLE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
                        })
                    });
                if media.is_empty() {
                    for path in subtitles {
                        let added = self.transport.request(json!(["sub-add", path, "select"]));
                        if added.is_err() && self.state.idle_active {
                            return Err("Open a video before you add subtitles".into());
                        }
                        added?;
                    }
                } else {
                    if !append && media.len() == 1 && !media[0].contains("://") {
                        let later = later_episodes(Path::new(&media[0]));
                        media.extend(later.iter().map(|path| path.to_string_lossy().into_owned()));
                    }
                    if !append {
                        self.persist_resume_before_switch()?;
                        self.queue.begin_replacement();
                    }
                    let plays = !append || (self.state.idle_active && self.paused_by_the_end());
                    let subtitle_files = subtitles
                        .iter()
                        .map(|path| path.replace(';', r"\;"))
                        .collect::<Vec<_>>()
                        .join(";");
                    let mut rest = media.as_slice();
                    if let Some((first, others)) = media
                        .split_first()
                        .filter(|_| !append || !subtitle_files.is_empty())
                    {
                        let mode = if append { "append-play" } else { "replace" };
                        self.transport.request(if subtitle_files.is_empty() {
                            json!(["loadfile", first, mode])
                        } else {
                            json!(["loadfile", first, mode, -1, {
                                "sub-files-add": subtitle_files,
                                "sid": "auto"
                            }])
                        })?;
                        if append {
                            self.queue.mark_edited();
                        }
                        rest = others;
                    }
                    self.append_media(rest, "append-play", append)?;
                    if !append {
                        self.track_replacement()?;
                    }
                    if plays {
                        self.set("pause", json!(false))?;
                    }
                }
            }
            Action::TogglePause if !self.state.idle_active => {
                let near_end = |state: &PlayerState, seconds| {
                    state.duration > 0.0 && state.time_pos >= state.duration - seconds
                };
                if self.state.eof_reached || near_end(&self.state, 1.0) {
                    self.refresh(&["pause", "duration", "time-pos", "eof-reached"]);
                    if self.state.pause && (self.state.eof_reached || near_end(&self.state, 0.25)) {
                        self.seek(json!(0), "absolute")?;
                    }
                    self.set("pause", json!(!self.state.pause))?;
                } else {
                    let mut answers = self
                        .transport
                        .request_all(vec![
                            json!(["cycle", "pause"]),
                            json!(["get_property", "pause"]),
                        ])
                        .into_iter();
                    answers.next().unwrap_or(Ok(Value::Null))?;
                    let paused = answers
                        .next()
                        .and_then(|answer| answer.ok()?.as_bool())
                        .unwrap_or(!self.state.pause);
                    self.state.apply("pause", json!(paused));
                    self.paused_by_person = paused;
                }
            }
            Action::SeekBy { delta } if !self.state.idle_active => {
                finite(delta)?;
                if self.seek_when_ready(json!(delta), "relative+exact")? {
                    let position = (self.state.time_pos + delta).max(0.0);
                    notice = Some(if self.state.duration > 0.0 {
                        self.state.time_pos = position.min(self.state.duration);
                        format!(
                            "{} / {}",
                            clock(self.state.time_pos),
                            clock(self.state.duration)
                        )
                    } else {
                        self.state.time_pos = position;
                        clock(position)
                    });
                }
            }
            Action::Seek { fraction, exact } => {
                let percent = finite(fraction)?.clamp(0.0, 1.0) * 100.0;
                self.seek_when_ready(
                    json!(percent),
                    if exact {
                        "absolute-percent+exact"
                    } else {
                        "absolute-percent+keyframes"
                    },
                )?;
            }
            Action::Jump { fraction } if self.state.duration > 0.0 => {
                self.seek_when_ready(
                    json!(finite(fraction)?.clamp(0.0, 1.0) * 100.0),
                    "absolute-percent",
                )?;
            }
            Action::SetVolume { value } => self.volume(value)?,
            Action::ChangeVolume { delta } => {
                self.refresh(&["volume", "mute"]);
                let value =
                    ((self.state.volume / 5.0).round() * 5.0 + finite(delta)?).clamp(0.0, 150.0);
                self.volume(value)?;
                notice = Some(format!("Volume {value}%"));
            }
            Action::ToggleMute => {
                self.refresh(&["mute"]);
                notice = Some(if self.state.mute { "Unmuted" } else { "Muted" }.into());
                self.set("mute", json!(!self.state.mute))?;
            }
            Action::SetSpeed { value } => {
                self.speed(value)?;
                notice = Some(format!("{value}×"));
            }
            Action::StepSpeed { direction } => {
                self.refresh(&["speed"]);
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
            Action::Previous if !self.state.idle_active => {
                self.refresh(&["time-pos", "playlist", "loop-playlist"]);
                let ended = self.paused_by_the_end();
                let restart = self.state.time_pos > 3.0
                    || self.state.playlist.len() < 2
                    || (self.on_first_queue_entry() && !repeats(&self.state.loop_playlist));
                if restart {
                    self.early_seeks = None;
                    self.seek(json!(0), "absolute")?;
                } else {
                    self.persist_resume_before_switch()?;
                    self.transport.request(json!(["playlist-prev"]))?;
                    self.queue.observe_change();
                }
                if ended {
                    self.set("pause", json!(false))?;
                }
            }
            Action::Next if !self.state.idle_active => {
                self.refresh(&["loop-playlist"]);
                if repeats(&self.state.loop_playlist) || !self.on_last_queue_entry()? {
                    self.persist_resume_before_switch()?;
                    let ended = self.paused_by_the_end();
                    self.transport.request(json!(["playlist-next"]))?;
                    self.queue.observe_change();
                    if ended {
                        self.set("pause", json!(false))?;
                    }
                }
            }
            Action::CycleRepeat => {
                self.refresh(&["loop-file", "loop-playlist"]);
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
                    let starts = !is_current || self.state.idle_active;
                    let ended = starts && self.paused_by_the_end();
                    if !is_current {
                        self.persist_resume_before_switch()?;
                    }
                    if starts {
                        self.transport
                            .request(json!(["playlist-play-index", index]))?;
                    }
                    self.queue.observe_change();
                    if ended {
                        self.set("pause", json!(false))?;
                    }
                }
            }
            Action::RemoveQueue { id } => {
                if let Some((index, is_current)) = self.queue_entry(id)? {
                    if is_current {
                        self.persist_resume_before_switch()?;
                    }
                    self.transport.request(json!(["playlist-remove", index]))?;
                    self.queue.mark_edited();
                }
            }
            Action::MoveQueue { id, before } => self.move_queue(id, before)?,
            Action::RefreshPlaylists => self.queue.refresh_playlist_names()?,
            Action::SavePlaylist { name } => self.save_playlist(name)?,
            Action::OpenPlaylist { name } => self.open_playlist(&name)?,
            Action::RemovePlaylist { name } => self.remove_playlist(&name)?,
            Action::ExportPlaylist { .. } => {
                return Err("Playlist export requires the native save dialog".into())
            }
            Action::FrameStep { .. } | Action::Screenshot
                if !self.state.idle_active && self.only_audio() =>
            {
                notice = Some("This media has no picture".into());
            }
            Action::FrameStep { backwards } if !self.state.idle_active => {
                self.transport.request(json!([if backwards {
                    "frame-back-step"
                } else {
                    "frame-step"
                }]))?;
                self.paused_by_person = true;
            }
            Action::ShiftSubtitles { delta } => {
                let delay = self.adjust_delay(DelayTrack::Subtitle, Some(delta))?;
                notice = Some(format!("Subtitle delay {delay:+.1}s"));
            }
            Action::AdjustDelay { track, adjustment } => {
                let delta = match adjustment {
                    Adjustment::Decrease => Some(-0.1),
                    Adjustment::Increase => Some(0.1),
                    Adjustment::Reset => None,
                };
                self.adjust_delay(track, delta)?;
            }
            Action::SetFill { fill } => self.set("panscan", json!(if fill { 1.0 } else { 0.0 }))?,
            Action::SetAspectRatio { ratio } => {
                self.set(
                    "video-aspect-override",
                    ratio.ratio().map_or(json!("no"), |value| json!(value)),
                )?;
                let value = self
                    .transport
                    .request(json!(["get_property", "video-aspect-override"]))?;
                self.state.apply("video-aspect-override", value);
            }
            Action::RotateVideo { reset } => {
                let angle = if reset {
                    0
                } else {
                    let current = self
                        .transport
                        .request(json!(["get_property", "video-rotate"]))?;
                    (current.as_i64().unwrap_or(0) + 90).rem_euclid(360)
                };
                self.set("video-rotate", json!(angle))?;
            }
            Action::SaveIntro { path, range } => {
                self.update_intro_range(path, Some(range))?;
                notice = Some("Intro timing saved".into());
            }
            Action::ClearIntro { path } if self.intro_ranges.contains_key(&path) => {
                self.update_intro_range(path, None)?;
                notice = Some("Intro timing removed".into());
            }
            Action::ClearIntro { path } => {
                self.ignore_detected_intro(path)?;
                notice = Some("Detected intro ignored".into());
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

    fn adjust_delay(&mut self, track: DelayTrack, delta: Option<f64>) -> Result<f64, String> {
        let property = match track {
            DelayTrack::Audio => "audio-delay",
            DelayTrack::Subtitle => "sub-delay",
        };
        let delay = if let Some(delta) = delta {
            let previous = self
                .transport
                .request(json!(["get_property", property]))?
                .as_f64()
                .unwrap_or(0.0);
            let value = finite(previous + finite(delta)?)?;
            (value * 1000.0).round() / 1000.0
        } else {
            0.0
        };
        self.set(property, json!(delay))?;
        Ok(delay)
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

pub mod markers;
mod queue;
