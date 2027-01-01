mod skip;
mod title;

use percent_encoding::percent_decode_str;
use reel_model::{Action, NoIntroReason, PlaybackProgress, TrackType, View};
use serde_json::Value;

pub use skip::{
    active_skip_with_markers, intro_from_current_chapter, Markers, SkipPrompt, SkipTarget,
};
pub use title::display_title;

pub fn no_intro_note(view: &View) -> Option<&'static str> {
    if view.intro_range.is_some()
        || view.detected_intro.is_some()
        || skip::has_labeled_intro(&view.state)
    {
        return None;
    }
    Some(match view.no_intro? {
        NoIntroReason::Checking => "Still checking this file for an intro.",
        NoIntroReason::NotLocal => "Reel only looks for intros in files on this computer.",
        NoIntroReason::Unreadable => "Reel could not read this file's audio, so it found no intro.",
        NoIntroReason::NotEpisode => {
            "Reel only looks for intros in episodes. This file name does not give a series and an episode number."
        }
        NoIntroReason::NothingToCompare => {
            "No intro found. There is no other episode of this season in this folder, and Reel has not learned this series' intro. If you mark it, Reel can look for it in other episodes."
        }
        NoIntroReason::NoSharedAudio => {
            "No intro found. This opening does not share enough audio with the episodes in this folder or with an intro Reel has learned."
        }
        NoIntroReason::NotLearned => {
            "No intro found. This opening does not match the intro Reel learned for this series."
        }
        NoIntroReason::Ignored => "You ignored the detected intro for this file.",
    })
}

pub fn clock(seconds: f64) -> String {
    let time = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    let (hours, minutes, seconds) = (time / 3600, time / 60 % 60, time % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub fn file_name(path: &str) -> String {
    let file = path
        .contains("://")
        .then(|| path.split(['?', '#']).next())
        .flatten()
        .filter(|file| {
            file.rsplit('/')
                .next()
                .is_some_and(title::has_media_extension)
        })
        .unwrap_or(path);
    let name = file
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path);
    percent_decode_str(name)
        .decode_utf8()
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| name.into())
}

const MIN_WINDOW: (f64, f64) = (440.0, 280.0);
const MIN_FITTED_WIDTH: f64 = 640.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowFit {
    preferred_width: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowFit {
    pub fn new(last: Option<Self>, current_width: f64, aspect: f64, max: (f64, f64)) -> Self {
        let preferred_width = last
            .filter(|fit| (fit.width - current_width).abs() < 2.0)
            .map_or(current_width, |fit| fit.preferred_width);
        let width = preferred_width.max(MIN_FITTED_WIDTH).min(max.0);
        let height = (width / aspect).min(max.1);
        Self {
            preferred_width,
            width: (height * aspect).max(MIN_WINDOW.0).round(),
            height: height.max(MIN_WINDOW.1).round(),
        }
    }
}

pub fn shift_after_growth(position: f64, lengths: (f64, f64), area: (f64, f64)) -> f64 {
    let (before, after) = lengths;
    let (start, end) = (area.0, area.0 + area.1);
    if after <= before || position + after <= end {
        return 0.0;
    }
    let target = (end.max(position + before) - after).max(start);
    (target - position).min(0.0)
}

pub fn queue_tooltip(title: &str, path: &str) -> String {
    if path.contains("://") {
        format!("{title}\n{path}")
    } else {
        title.into()
    }
}

pub fn pasted_paths(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(pasted_path)
        .collect::<Option<_>>()
        .unwrap_or_default()
}

fn pasted_path(text: &str) -> Option<String> {
    let text = text.trim().trim_matches('"');
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    (lower.starts_with("https://")
        || lower.starts_with("http://")
        || text.starts_with("\\\\")
        || (bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\')))
    .then(|| text.to_owned())
}

#[derive(Clone, Debug)]
pub enum Shortcut {
    Player(Action),
    Fullscreen,
    Queue,
    Pin,
    Help,
}

pub fn shortcut(key: &str, control: bool) -> Option<Shortcut> {
    use Action::*;
    use Shortcut::*;
    if control {
        return (key.eq_ignore_ascii_case("o")).then_some(Player(OpenFiles {
            append: false,
            subtitles: false,
        }));
    }
    Some(match key.to_ascii_lowercase().as_str() {
        " " | "k" => Player(TogglePause),
        "arrowleft" => Player(SeekBy { delta: -5.0 }),
        "arrowright" => Player(SeekBy { delta: 5.0 }),
        "j" => Player(SeekBy { delta: -10.0 }),
        "l" => Player(SeekBy { delta: 10.0 }),
        "arrowup" => Player(ChangeVolume { delta: 5.0 }),
        "arrowdown" => Player(ChangeVolume { delta: -5.0 }),
        "m" => Player(ToggleMute),
        "," => Player(FrameStep { backwards: true }),
        "." => Player(FrameStep { backwards: false }),
        "[" => Player(StepSpeed { direction: -1 }),
        "]" => Player(StepSpeed { direction: 1 }),
        "p" => Player(Previous),
        "n" => Player(Next),
        "c" => Player(CycleTrack {
            track_type: TrackType::Sub,
        }),
        "a" => Player(CycleTrack {
            track_type: TrackType::Audio,
        }),
        "z" => Player(ShiftSubtitles { delta: -0.1 }),
        "x" => Player(ShiftSubtitles { delta: 0.1 }),
        "s" => Player(Screenshot),
        "f" | "f11" | "enter" => Fullscreen,
        "q" => Queue,
        "t" => Pin,
        "?" => Help,
        digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => Player(Jump {
            fraction: f64::from(digit.as_bytes()[0] - b'0') / 10.0,
        }),
        _ => return None,
    })
}

pub fn repeats_while_held(shortcut: &Shortcut) -> bool {
    matches!(
        shortcut,
        Shortcut::Player(
            Action::SeekBy { .. }
                | Action::ChangeVolume { .. }
                | Action::FrameStep { .. }
                | Action::StepSpeed { .. }
                | Action::ShiftSubtitles { .. }
        )
    )
}

pub fn browser_command(key: &str, control: bool) -> bool {
    let key = key.to_ascii_lowercase();
    if control {
        key.chars().count() == 1 && !"acivxyz".contains(&key)
    } else {
        ["f3", "f5", "f7"].contains(&key.as_str())
    }
}

const WHEEL_STEP_PIXELS: f64 = 100.0;
const WHEEL_ROUNDING_PIXELS: f64 = 0.5;

#[derive(Default)]
pub struct WheelVolume {
    pixels: f64,
}

impl WheelVolume {
    pub fn scroll(&mut self, delta_y: f64) -> Option<Action> {
        if self.pixels * delta_y < 0.0 {
            self.pixels = 0.0;
        }
        self.pixels += delta_y;
        let rounded = self.pixels + WHEEL_ROUNDING_PIXELS.copysign(self.pixels);
        let steps = (rounded / WHEEL_STEP_PIXELS).trunc();
        if steps == 0.0 {
            return None;
        }
        self.pixels = (self.pixels.abs() - steps.abs() * WHEEL_STEP_PIXELS)
            .max(0.0)
            .copysign(self.pixels);
        Some(Action::ChangeVolume {
            delta: -5.0 * steps,
        })
    }
}

pub fn replaces_preview(previous: &Action, next: &Action) -> bool {
    matches!(
        (previous, next),
        (
            Action::Seek { exact: false, .. },
            Action::Seek { exact: false, .. }
        ) | (
            Action::SetSubtitleAppearance { .. },
            Action::SetSubtitleAppearance { .. }
        ) | (Action::SetVolume { .. }, Action::SetVolume { .. })
    )
}

pub fn accept_revision(current: Option<u64>, next: u64) -> bool {
    current.is_none_or(|revision| next > revision)
}

const FULL_QUEUE_ROWS: usize = 60;
const QUEUE_ROW_STEP: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueScroll {
    first: usize,
    visible: usize,
}

impl QueueScroll {
    pub fn at(first: usize, visible: usize) -> Self {
        Self {
            first: first / QUEUE_ROW_STEP * QUEUE_ROW_STEP,
            visible: visible.next_multiple_of(QUEUE_ROW_STEP),
        }
    }

    pub fn rendered(self, total: usize) -> std::ops::Range<usize> {
        if total <= FULL_QUEUE_ROWS {
            return 0..total;
        }
        let end = (self.first + self.visible + 2 * QUEUE_ROW_STEP).min(total);
        let start = self
            .first
            .min(end.saturating_sub(self.visible))
            .saturating_sub(QUEUE_ROW_STEP);
        start..end
    }
}

pub fn record_progress(
    latest: &mut Option<PlaybackProgress>,
    view: Option<&mut View>,
    progress: PlaybackProgress,
) -> bool {
    if !accept_revision(latest.map(|current| current.revision), progress.revision) {
        return false;
    }
    *latest = Some(progress);
    view.is_some_and(|view| progress.apply_to(view))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerWake {
    visible: bool,
    last_wake: f64,
}

impl PointerWake {
    pub fn shown(now: f64) -> Self {
        Self {
            visible: true,
            last_wake: now,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn last_wake(&self) -> f64 {
        self.last_wake
    }

    pub fn wake(&mut self, now: f64) -> bool {
        let hidden_to_shown = !self.visible;
        self.visible = true;
        self.last_wake = now;
        hidden_to_shown
    }

    pub fn hide(&mut self) -> bool {
        if self.visible {
            self.visible = false;
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
pub struct Scrub {
    value: Option<f64>,
    request: Option<u64>,
}

impl Scrub {
    pub fn value(&self) -> Option<f64> {
        self.value
    }

    pub fn seek(&mut self, value: f64, commit: Option<u64>) {
        self.value = Some(value);
        self.request = commit;
    }

    pub fn uncommitted(&self) -> Option<f64> {
        self.value.filter(|_| self.request.is_none())
    }

    pub fn completed(&mut self, request: u64) -> bool {
        let committed = self.request == Some(request);
        if committed {
            *self = Self::default();
        }
        committed
    }
}

#[derive(Default)]
pub struct SurfacePress(Option<(i32, i32)>);

impl SurfacePress {
    pub fn at(x: i32, y: i32) -> Self {
        Self(Some((x, y)))
    }

    pub fn drags(&mut self, position: (i32, i32), held: bool, fullscreen: bool) -> bool {
        if !held {
            self.0 = None;
        }
        let moved = self
            .0
            .is_some_and(|(x, y)| f64::from(position.0 - x).hypot(f64::from(position.1 - y)) > 6.0);
        let drags = moved && !fullscreen;
        if drags {
            self.0 = None;
        }
        drags
    }

    pub fn click(&mut self) -> bool {
        self.0.take().is_some()
    }
}

pub fn repeat_label(file: &Value, playlist: &Value) -> &'static str {
    if reel_model::repeats(file) {
        "Repeat one"
    } else if reel_model::repeats(playlist) {
        "Repeat all"
    } else {
        "Repeat off"
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_missing_intro_note_yields_to_every_intro_source() {
        let mut view = View {
            no_intro: Some(NoIntroReason::NothingToCompare),
            ..View::default()
        };
        assert!(no_intro_note(&view).is_some_and(|note| note.starts_with("No intro found")));
        let range = reel_model::IntroRange {
            start: 10.0,
            end: 80.0,
        };
        view.intro_range = Some(range);
        assert_eq!(no_intro_note(&view), None);
        view.intro_range = None;
        view.detected_intro = Some(range);
        assert_eq!(no_intro_note(&view), None);
        view.detected_intro = None;
        view.state.duration = 3000.0;
        view.state.chapter_list = vec![
            reel_model::Chapter {
                time: 10.0,
                title: Some("Intro".into()),
            },
            reel_model::Chapter {
                time: 80.0,
                title: None,
            },
        ];
        assert_eq!(no_intro_note(&view), None);
    }

    use super::*;
    use reel_model::PlayerState;
    use serde_json::json;

    #[test]
    fn display_contract() {
        assert_eq!(clock(3661.9), "1:01:01");
        assert_eq!(clock(-1.0), "0:00");
        assert_eq!(clock(f64::NAN), "0:00");
        assert_eq!(file_name(r"C:\Films\A%20B.mkv"), "A B.mkv");
        assert_eq!(file_name("https://host/a%FF.mkv"), "a%FF.mkv");
        assert_eq!(repeat_label(&json!("no"), &json!("inf")), "Repeat all");
    }

    #[test]
    fn a_window_returns_to_its_width_after_an_upright_video() {
        let max = (1766.4, 956.8);
        let size = |fit: WindowFit| (fit.width, fit.height);
        let wide = WindowFit::new(None, 1120.0, 16.0 / 9.0, max);
        assert_eq!(size(wide), (1120.0, 630.0));
        let upright = WindowFit::new(Some(wide), 1120.0, 9.0 / 16.0, max);
        assert_eq!(size(upright), (538.0, 957.0));
        let next = WindowFit::new(Some(upright), 538.0, 16.0 / 9.0, max);
        assert_eq!(size(next), (1120.0, 630.0));
        let resized = WindowFit::new(Some(upright), 800.0, 16.0 / 9.0, max);
        assert_eq!(size(resized), (800.0, 450.0));
        let narrow = WindowFit::new(None, 1120.0, 9.0 / 16.0, (1177.6, 607.2));
        assert_eq!(size(narrow), (440.0, 607.0));
        let restored = WindowFit::new(Some(narrow), 440.0, 16.0 / 9.0, (1177.6, 607.2));
        assert_eq!(restored.height, 607.0);
    }

    #[test]
    fn a_fitted_window_stays_on_its_screen() {
        let screen = (0.0, 1040.0);
        assert_eq!(shift_after_growth(210.0, (660.0, 957.0), screen), -127.0);
        assert_eq!(shift_after_growth(50.0, (280.0, 630.0), screen), 0.0);
        assert_eq!(shift_after_growth(300.0, (660.0, 1200.0), screen), -300.0);
        assert_eq!(shift_after_growth(-30.0, (660.0, 1200.0), screen), 0.0);
        assert_eq!(
            shift_after_growth(2500.0, (440.0, 1120.0), (1920.0, 1280.0)),
            -420.0
        );
    }

    #[test]
    fn a_window_that_did_not_grow_stays_where_the_person_put_it() {
        let screen = (0.0, 1920.0);
        assert_eq!(shift_after_growth(1400.0, (1120.0, 1120.0), screen), 0.0);
        assert_eq!(shift_after_growth(1400.0, (1120.0, 538.0), screen), 0.0);
        assert_eq!(shift_after_growth(-300.0, (1120.0, 1120.0), screen), 0.0);
        assert_eq!(shift_after_growth(1400.0, (1000.0, 1120.0), screen), -120.0);
    }

    #[test]
    fn a_link_is_named_by_its_file_and_not_by_its_query() {
        for (link, name) in [
            ("https://host/a/Film.mkv?token=x/y", "Film.mkv"),
            ("https://host/Film%20One.mp4#t=10", "Film One.mp4"),
            ("https://host/watch?v=abc", "watch?v=abc"),
            ("https://host/?file=Film.mkv", "?file=Film.mkv"),
            ("https://host/Film.mkv", "Film.mkv"),
            (r"C:\Films\What #1.mkv", "What #1.mkv"),
            ("https://host/", "https://host/"),
        ] {
            assert_eq!(file_name(link), name, "{link}");
        }
    }

    #[test]
    fn links_with_the_same_file_name_have_different_tooltips() {
        let tooltip = |path| queue_tooltip(&display_title(&file_name(path)), path);
        assert_eq!(
            tooltip("https://host/master.m3u8?id=1"),
            "master\nhttps://host/master.m3u8?id=1"
        );
        assert_ne!(
            tooltip("https://host/master.m3u8?id=1"),
            tooltip("https://host/master.m3u8?id=2")
        );
        assert_eq!(tooltip(r"C:\Films\Film.mkv"), "Film");
    }

    #[test]
    fn shortcuts_cover_playback_without_ctrl_leaking() {
        for key in [
            " ",
            "k",
            "ArrowLeft",
            "ArrowRight",
            "j",
            "l",
            "ArrowUp",
            "ArrowDown",
            "m",
            ",",
            ".",
            "[",
            "]",
            "p",
            "n",
            "c",
            "a",
            "z",
            "x",
            "s",
            "f",
            "F11",
            "Enter",
            "q",
            "t",
            "?",
        ] {
            assert!(shortcut(key, false).is_some(), "{key}");
            assert!(shortcut(key, true).is_none(), "Ctrl+{key}");
        }
        assert!(matches!(
            shortcut("O", true),
            Some(Shortcut::Player(Action::OpenFiles {
                append: false,
                subtitles: false
            }))
        ));
        assert!(matches!(
            shortcut("9", false),
            Some(Shortcut::Player(Action::Jump { fraction: 0.9 }))
        ));
    }

    #[test]
    fn only_adjustments_repeat_while_a_key_is_held() {
        let repeating: Vec<&str> = [
            " ",
            "k",
            "ArrowLeft",
            "ArrowRight",
            "j",
            "l",
            "ArrowUp",
            "ArrowDown",
            "m",
            ",",
            ".",
            "[",
            "]",
            "p",
            "n",
            "c",
            "a",
            "z",
            "x",
            "s",
            "f",
            "F11",
            "Enter",
            "q",
            "t",
            "?",
            "5",
        ]
        .into_iter()
        .filter(|key| repeats_while_held(&shortcut(key, false).unwrap()))
        .collect();
        assert_eq!(
            repeating,
            [
                "ArrowLeft",
                "ArrowRight",
                "j",
                "l",
                "ArrowUp",
                "ArrowDown",
                ",",
                ".",
                "[",
                "]",
                "z",
                "x"
            ]
        );
    }

    #[test]
    fn browser_commands_are_blocked_without_losing_text_editing() {
        for (key, control) in [
            ("F5", false),
            ("r", true),
            ("P", true),
            ("+", true),
            ("0", true),
        ] {
            assert!(browser_command(key, control), "{key}");
        }
        for (key, control) in [
            ("F11", false),
            ("r", false),
            ("c", true),
            ("V", true),
            ("Backspace", true),
            ("ArrowLeft", true),
            ("Tab", false),
        ] {
            assert!(!browser_command(key, control), "{key}");
        }
    }

    #[test]
    fn pasting_copied_files_opens_all_of_them_or_nothing() {
        assert_eq!(
            pasted_paths("\"C:\\a.mkv\"\r\n\"C:\\b.mkv\"\r\n"),
            [r"C:\a.mkv", r"C:\b.mkv"]
        );
        assert!(pasted_paths("https://example/video\nand more words").is_empty());
        assert!(pasted_paths("\n").is_empty());
    }

    #[test]
    fn paste_only_accepts_supported_paths_and_urls() {
        for text in [
            "https://example/video",
            "HTTP://example/video",
            r#""C:\video.mkv""#,
            r"\\server\video",
        ] {
            assert!(pasted_path(text).is_some(), "{text}");
        }
        for text in ["", "javascript:alert(1)", "hello", "c:", "/relative"] {
            assert!(pasted_path(text).is_none(), "{text}");
        }
    }

    #[test]
    fn wheel_volume_follows_scroll_distance() {
        let mut wheel = WheelVolume::default();
        let mut scroll = |deltas: &[f64]| -> Vec<f64> {
            deltas
                .iter()
                .filter_map(|delta| match wheel.scroll(*delta) {
                    Some(Action::ChangeVolume { delta }) => Some(delta),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(scroll(&[-100.0, -99.999, 100.0]), [5.0, 5.0, -5.0]);
        assert_eq!(scroll(&[4.0; 60]), [-5.0, -5.0]);
        assert!(scroll(&[0.0]).is_empty());
        assert!(scroll(&[-90.0]).is_empty());
        assert_eq!(scroll(&[-10.0]), [5.0]);
        assert!(scroll(&[90.0, -90.0]).is_empty());
        assert_eq!(scroll(&[-260.0]), [15.0]);
    }

    #[test]
    fn wheel_rounding_does_not_count_toward_a_reverse_scroll() {
        let mut wheel = WheelVolume::default();
        assert!(matches!(
            wheel.scroll(99.6),
            Some(Action::ChangeVolume { delta: -5.0 })
        ));
        assert!(wheel.scroll(-99.4).is_none());
        assert!(matches!(
            wheel.scroll(-0.6),
            Some(Action::ChangeVolume { delta: 5.0 })
        ));
    }

    #[test]
    fn preview_coalescing_never_crosses_commits_or_unrelated_actions() {
        let preview = Action::Seek {
            fraction: 0.2,
            exact: false,
        };
        let commit = Action::Seek {
            fraction: 0.5,
            exact: true,
        };
        let appearance = Action::SetSubtitleAppearance {
            value: Default::default(),
        };
        assert!(replaces_preview(&preview, &preview));
        assert!(replaces_preview(&appearance, &appearance));
        for barrier in [&commit, &Action::TogglePause, &Action::Next, &appearance] {
            assert!(!replaces_preview(&preview, barrier));
            assert!(!replaces_preview(barrier, &preview));
        }
        assert!(!replaces_preview(&commit, &commit));
        let volume = Action::SetVolume { value: 37.0 };
        let relative = Action::ChangeVolume { delta: 5.0 };
        assert!(replaces_preview(
            &volume,
            &Action::SetVolume { value: 50.0 }
        ));
        for barrier in [&relative, &Action::ToggleMute, &preview] {
            assert!(!replaces_preview(&volume, barrier));
            assert!(!replaces_preview(barrier, &volume));
        }
    }

    #[test]
    fn progress_waits_for_its_snapshot_and_ignores_out_of_order_positions() {
        let mut latest = None;
        let mut view = View {
            revision: 2,
            ..View::default()
        };
        let progress = PlaybackProgress {
            revision: 4,
            state_revision: 3,
            time_pos: 12.0,
            demuxer_cache_time: 21.0,
        };
        assert!(!record_progress(&mut latest, Some(&mut view), progress));
        assert_eq!(view.state.time_pos, 0.0);
        view.revision = 3;
        assert!(latest.unwrap().apply_to(&mut view));
        assert_eq!(view.state.time_pos, 12.0);
        assert_eq!(view.state.demuxer_cache_time, 21.0);

        let newer_progress = PlaybackProgress {
            revision: 5,
            time_pos: 13.0,
            ..progress
        };
        assert!(record_progress(
            &mut latest,
            Some(&mut view),
            newer_progress
        ));
        assert!(!record_progress(&mut latest, Some(&mut view), progress));
        assert_eq!(view.state.time_pos, 13.0);

        view.revision = 6;
        view.state.time_pos = 0.0;
        assert!(!latest.unwrap().apply_to(&mut view));
        assert_eq!(view.state.time_pos, 0.0);
    }

    #[test]
    fn initial_zero_is_accepted_but_old_snapshots_never_roll_back() {
        assert!(accept_revision(None, 0));
        assert!(accept_revision(Some(0), 1));
        assert!(!accept_revision(Some(2), 1));
        assert!(!accept_revision(Some(2), 2));
    }

    #[test]
    fn pointer_wake_renders_only_on_hidden_to_shown() {
        let mut state = PointerWake::shown(100.0);
        assert!(state.is_visible());
        assert_eq!(state.last_wake(), 100.0);

        let mut renders = 0;
        for i in 1..=100 {
            renders += usize::from(state.wake(100.0 + f64::from(i)));
        }
        assert_eq!(renders, 0, "visible pointer moves must not re-render");
        assert_eq!(state.last_wake(), 200.0, "wake clock still advances");

        assert!(state.hide(), "hiding visible chrome is a visible change");
        assert!(!state.is_visible());
        assert!(state.wake(300.0), "hidden-to-shown must render immediately");
        assert!(state.is_visible());

        assert!(!state.wake(301.0));
    }

    #[test]
    fn a_scrub_stays_uncommitted_until_its_exact_seek_is_answered() {
        let mut scrub = Scrub::default();
        assert_eq!(scrub.uncommitted(), None);
        scrub.seek(40.0, None);
        scrub.seek(0.0, None);
        assert_eq!(scrub.uncommitted(), Some(0.0));
        assert!(!scrub.completed(2));
        scrub.seek(0.0, Some(3));
        assert_eq!(scrub.uncommitted(), None);
        assert_eq!(scrub.value(), Some(0.0));
        assert!(!scrub.completed(2));
        assert!(scrub.completed(3));
        assert_eq!(scrub.value(), None);
    }

    #[test]
    fn a_new_scrub_outlives_the_answer_to_the_previous_one() {
        let mut scrub = Scrub::default();
        scrub.seek(10.0, Some(1));
        scrub.seek(20.0, None);
        assert!(!scrub.completed(1));
        assert_eq!(scrub.uncommitted(), Some(20.0));
    }

    #[test]
    fn a_surface_press_drags_only_while_the_button_is_held() {
        let mut press = SurfacePress::at(100, 100);
        assert!(!press.drags((104, 104), true, false));
        assert!(press.drags((110, 100), true, false));
        assert!(!press.click());

        let mut released = SurfacePress::at(100, 100);
        assert!(!released.drags((110, 100), false, false));
        assert!(!released.drags((200, 100), true, false));
        assert!(!released.click());

        let mut fullscreen = SurfacePress::at(100, 100);
        assert!(!fullscreen.drags((200, 100), true, true));
        assert!(fullscreen.click());
        assert!(!fullscreen.click());
    }

    #[test]
    fn a_long_queue_renders_only_the_rows_around_the_scroll_position() {
        assert_eq!(QueueScroll::at(0, 15).rendered(60), 0..60);
        for (first, visible, total) in [
            (0, 15, 61),
            (0, 15, 1500),
            (733, 15, 1500),
            (1485, 15, 1500),
            (9999, 40, 90),
        ] {
            let rows = QueueScroll::at(first, visible).rendered(total);
            let last = (first + visible).min(total);
            assert!(
                rows.start <= last.saturating_sub(visible),
                "{first}: {rows:?}"
            );
            assert!(rows.end >= last && rows.end <= total, "{first}: {rows:?}");
            assert!(rows.len() <= visible + 50, "{first}: {rows:?}");
        }
    }

    #[test]
    fn an_omitted_queue_is_restored_only_from_the_same_queue() {
        let known = View {
            queue_revision: 4,
            state: PlayerState {
                playlist: serde_json::from_str(r#"[{"id":9,"filename":"a.mkv"}]"#).unwrap(),
                ..PlayerState::default()
            },
            ..View::default()
        };
        let sent = serde_json::to_string(&known.without_queue()).unwrap();
        let mut received: View = serde_json::from_str(&sent).unwrap();
        assert!(received.state.playlist.is_empty());
        assert!(received.restore_queue(&known));
        assert_eq!(received, known);
        let mut newer = View {
            queue_revision: 5,
            ..known.without_queue()
        };
        assert!(!newer.restore_queue(&known));
    }
}
