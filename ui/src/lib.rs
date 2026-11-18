use percent_encoding::percent_decode_str;
use reel_model::{Action, PlaybackProgress, TrackType, View};
use serde_json::Value;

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
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path);
    percent_decode_str(name)
        .decode_utf8()
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| name.into())
}

pub fn pasted_path(text: &str) -> Option<String> {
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

/// Pointer-driven visibility state for the playback chrome.
///
/// Yew re-renders a component only when its `update` returns `true`. Pointer
/// movement refreshes the wake timestamp on every event, but that timestamp
/// is not rendered. The only visible change a wake can make is bringing hidden
/// controls back into view. Keeping the decision in this DOM-free type lets
/// native unit tests count the render requests a burst of pointer events
/// produces without driving a browser.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerWake {
    visible: bool,
    last_wake: f64,
}

impl PointerWake {
    /// Controls visible, with the wake clock starting at `now`.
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

    /// Record a wake at `now`. Returns `true` only when hidden controls became
    /// visible, the single case where pointer movement must request a render.
    pub fn wake(&mut self, now: f64) -> bool {
        let hidden_to_shown = !self.visible;
        self.visible = true;
        self.last_wake = now;
        hidden_to_shown
    }

    /// Auto-hide the controls. Returns `true` when visibility actually changed.
    pub fn hide(&mut self) -> bool {
        if self.visible {
            self.visible = false;
            true
        } else {
            false
        }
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
    use super::*;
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

        // Controls already visible: a long burst of pointer movement must
        // refresh the wake clock without requesting a single render.
        let mut renders = 0;
        for i in 1..=100 {
            renders += usize::from(state.wake(100.0 + f64::from(i)));
        }
        assert_eq!(renders, 0, "visible pointer moves must not re-render");
        assert_eq!(state.last_wake(), 200.0, "wake clock still advances");

        // Auto-hide, then the first move must show controls immediately.
        assert!(state.hide(), "hiding visible chrome is a visible change");
        assert!(!state.is_visible());
        assert!(state.wake(300.0), "hidden-to-shown must render immediately");
        assert!(state.is_visible());

        // Once shown again, subsequent moves resume the no-render path.
        assert!(!state.wake(301.0));
    }

    #[test]
    fn pointer_wake_render_count_matches_expected_sequence() {
        // Model: visible + 3 moves, hide, move (show), 5 moves, hide, move.
        // Render requests expected: hide + show + hide + show = 4.
        let mut state = PointerWake::shown(0.0);
        let mut renders = 0;
        for t in 1..=3 {
            renders += usize::from(state.wake(f64::from(t)));
        }
        renders += usize::from(state.hide());
        renders += usize::from(state.wake(10.0));
        for t in 11..=15 {
            renders += usize::from(state.wake(f64::from(t)));
        }
        renders += usize::from(state.hide());
        renders += usize::from(state.wake(20.0));

        assert_eq!(renders, 4);
        assert!(state.is_visible());
    }
}
