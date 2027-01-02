use super::*;
use std::collections::HashMap;

#[derive(Default)]
struct RecordingMpv {
    commands: Vec<Value>,
    properties: HashMap<String, Value>,
    unavailable: Vec<&'static str>,
    lists: Vec<String>,
    reads: Vec<String>,
    fail: Option<String>,
}
impl RecordingMpv {
    fn property(&mut self, name: &str) -> Value {
        self.reads.push(name.into());
        let entries = self.properties.get("playlist").and_then(Value::as_array);
        let position = |entries: &Vec<Value>| {
            let current = entries.iter().position(|entry| entry["current"] == true);
            json!(current.map_or(-1, |index| index as i64))
        };
        let derived = match name {
            "playlist-current-pos" => entries.map(position),
            "playlist-count" => entries.map(|entries| json!(entries.len())),
            _ => name
                .strip_prefix("playlist/")
                .and_then(|rest| rest.strip_suffix("/id")?.parse::<usize>().ok())
                .and_then(|index| Some(entries?.get(index)?["id"].clone())),
        };
        derived
            .or_else(|| self.properties.get(name).cloned())
            .unwrap_or(Value::Null)
    }
}
impl Transport for RecordingMpv {
    fn request(&mut self, command: Value) -> Result<Value, String> {
        if self.fail.as_deref() == command[0].as_str() {
            return Err("mpv rejected command".into());
        }
        if command[0] == "loadlist" {
            self.lists
                .push(std::fs::read_to_string(command[1].as_str().unwrap()).unwrap());
        }
        if command[0] == "get_property" {
            if self.unavailable.iter().any(|name| command[1] == *name) {
                return Err("property unavailable".into());
            }
            return Ok(self.property(command[1].as_str().unwrap()));
        }
        self.commands.push(command.clone());
        if command[0] == "set_property" {
            self.properties
                .insert(command[1].as_str().unwrap().into(), command[2].clone());
        }
        if command[0] == "cycle" {
            let name = command[1].as_str().unwrap();
            let on = self.properties.get(name) != Some(&json!(false));
            self.properties.insert(name.into(), json!(!on));
        }
        Ok(Value::Null)
    }
}
fn player() -> Player<RecordingMpv> {
    let unique = format!(
        "reel-player-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    Player::new(
        RecordingMpv::default(),
        std::env::temp_dir().join(unique).join("preferences.json"),
    )
}

fn set_position(p: &mut Player<RecordingMpv>, position: f64, duration: f64) {
    p.state.time_pos = position;
    p.state.duration = duration;
    p.transport
        .properties
        .insert("time-pos".into(), json!(position));
    p.transport
        .properties
        .insert("duration".into(), json!(duration));
}

#[test]
fn intro_ranges_persist_for_each_video_and_can_be_cleared() {
    let mut p = player();
    let first = "episode-1.mkv";
    let second = "episode-2.mkv";
    let range = IntroRange {
        start: 100.0,
        end: 191.0,
    };
    p.state.idle_active = false;
    set_position(&mut p, 120.0, 3000.0);
    p.state.path = Some(first.into());
    p.dispatch(Action::SaveIntro {
        path: first.into(),
        range,
    })
    .unwrap();
    assert_eq!(p.view().intro_range, Some(range));

    let mut reopened = Player::new(RecordingMpv::default(), p.preferences_path.clone());
    reopened.state = p.state.clone();
    assert_eq!(reopened.view().intro_range, Some(range));
    reopened.state.path = Some(second.into());
    assert_eq!(reopened.view().intro_range, None);
    assert!(reopened
        .dispatch(Action::ClearIntro { path: first.into() })
        .is_err());
    assert!(reopened
        .dispatch(Action::SaveIntro {
            path: second.into(),
            range: IntroRange {
                start: 100.0,
                end: 3001.0
            },
        })
        .is_err());
    reopened
        .dispatch(Action::SaveIntro {
            path: second.into(),
            range,
        })
        .unwrap();

    p.dispatch(Action::ClearIntro { path: first.into() })
        .unwrap();
    let mut cleared = Player::new(RecordingMpv::default(), p.preferences_path.clone());
    cleared.state = p.state.clone();
    assert_eq!(cleared.view().intro_range, None);
    cleared.state.path = Some(second.into());
    assert_eq!(cleared.view().intro_range, Some(range));
}

#[test]
fn detected_markers_reach_the_view_and_can_be_ignored() {
    let mut p = player();
    let media = "episode-3.mkv";
    let detected = Markers {
        intro: Some(IntroRange {
            start: 92.2,
            end: 190.9,
        }),
        credits: Some(3285.7),
        ..Markers::default()
    };
    p.state.idle_active = false;
    set_position(&mut p, 120.0, 3332.0);
    p.set_markers("other.mkv".into(), detected.clone());
    assert_eq!(p.view().detected_intro, None);
    p.state.path = Some(media.into());
    let revision = p.revision();
    p.set_markers(media.into(), detected.clone());
    assert!(p.revision() > revision);
    assert_eq!(p.view().detected_intro, detected.intro);
    assert_eq!(p.view().credits_start, Some(3285.7));
    let store = p.preferences_path.with_file_name("markers.json");
    p.dispatch(Action::ClearIntro { path: media.into() })
        .unwrap();
    assert_eq!(p.view().detected_intro, None);
    assert_eq!(p.view().credits_start, Some(3285.7));
    let saved: BTreeMap<String, Markers> = read_json_or_default(&store).unwrap();
    assert!(saved[media].intro_dismissed);
    assert_eq!(saved[media].version, 0);
    markers::edit_store(&store, |entries| {
        entries.insert(
            media.into(),
            Markers {
                size: 1,
                modified: 1,
                ..Markers::default()
            },
        );
    })
    .unwrap();
    p.dispatch(Action::ClearIntro { path: media.into() })
        .unwrap();
    let replaced: BTreeMap<String, Markers> = read_json_or_default(&store).unwrap();
    assert_eq!(
        (replaced[media].size, replaced[media].intro),
        (detected.size, detected.intro)
    );
    assert!(replaced[media].intro_dismissed);
    p.state.path = Some("other.mkv".into());
    assert!(p
        .dispatch(Action::ClearIntro { path: media.into() })
        .is_err());
}

#[test]
fn the_view_says_why_there_is_no_intro_and_saving_one_asks_for_analysis() {
    let mut p = player();
    let media = "Show.S01E01.mkv";
    p.state.idle_active = false;
    p.state.path = Some(media.into());
    set_position(&mut p, 120.0, 3000.0);
    assert_eq!(p.view().no_intro, Some(NoIntroReason::Checking));
    p.set_markers(
        media.into(),
        Markers {
            no_intro: Some(NoIntroReason::NothingToCompare),
            ..Markers::default()
        },
    );
    assert_eq!(p.view().no_intro, Some(NoIntroReason::NothingToCompare));
    p.dispatch(Action::SaveIntro {
        path: media.into(),
        range: IntroRange {
            start: 100.0,
            end: 191.0,
        },
    })
    .unwrap();
    assert!(std::mem::take(&mut p.intro_changed));
    p.dispatch(Action::ClearIntro { path: media.into() })
        .unwrap();
    assert!(p.intro_changed);
}

#[test]
fn ignoring_a_learned_match_forgets_the_detected_source_only() {
    let mut p = player();
    let media = "Show.S01E05.mkv";
    let library = p.preferences_path.with_file_name("intro-prints.json");
    let print = |path: &str, origin: &str| {
        json!({
            "season": 1,
            "source": { "path": path, "size": 1, "modified": 1 },
            "origin": origin,
            "range": { "start": 1.0, "end": 41.0 },
            "version": 1,
            "frames": "0000000f"
        })
    };
    write_json(
        &library,
        &json!({ "show": [print("detected.mkv", "Detected"), print("saved.mkv", "Saved")] }),
    )
    .unwrap();
    p.state.idle_active = false;
    p.state.path = Some(media.into());
    set_position(&mut p, 20.0, 3000.0);
    p.set_markers(
        media.into(),
        Markers {
            intro: Some(IntroRange {
                start: 1.0,
                end: 41.0,
            }),
            matched: Some("detected.mkv".into()),
            ..Markers::default()
        },
    );
    p.dispatch(Action::ClearIntro { path: media.into() })
        .unwrap();
    assert_eq!(p.view().detected_intro, None);
    assert_eq!(p.view().no_intro, Some(NoIntroReason::Ignored));
    let left: Value = read_json_or_default(&library).unwrap();
    assert_eq!(left["show"].as_array().unwrap().len(), 1);
    assert_eq!(left["show"][0]["source"]["path"], "saved.mkv");
}

#[test]
fn opening_one_episode_queues_the_later_episodes() {
    let dir = std::env::temp_dir().join(format!("reel-autoqueue-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "Show.S01E01.mkv",
        "Show.S01E02.mkv",
        "Show.S01E03.mkv",
        "Movie.2020.mkv",
    ] {
        std::fs::write(dir.join(name), b"").unwrap();
    }
    let loaded = |p: &Player<RecordingMpv>| {
        p.transport
            .commands
            .iter()
            .filter(|command| command[0] == "loadfile")
            .map(|command| {
                let path = command[1].as_str().unwrap();
                let name = Path::new(path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                (name, command[2].as_str().unwrap().to_string())
            })
            .collect::<Vec<_>>()
    };
    let mut p = player();
    p.dispatch(Action::OpenPaths {
        paths: vec![dir.join("Show.S01E02.mkv").to_string_lossy().into_owned()],
        append: false,
    })
    .unwrap();
    assert_eq!(
        loaded(&p),
        [
            ("Show.S01E02.mkv".to_string(), "replace".to_string()),
            ("Show.S01E03.mkv".to_string(), "append-play".to_string()),
        ]
    );
    let mut movie = player();
    movie
        .dispatch(Action::OpenPaths {
            paths: vec![dir.join("Movie.2020.mkv").to_string_lossy().into_owned()],
            append: false,
        })
        .unwrap();
    assert_eq!(loaded(&movie).len(), 1);
    let mut appended = player();
    appended
        .dispatch(Action::OpenPaths {
            paths: vec![dir.join("Show.S01E01.mkv").to_string_lossy().into_owned()],
            append: true,
        })
        .unwrap();
    assert_eq!(loaded(&appended).len(), 1);
    let queue_path = dir.join("profile").join("queue.json");
    std::fs::create_dir_all(queue_path.parent().unwrap()).unwrap();
    std::fs::write(
        &queue_path,
        serde_json::to_vec(&json!({
            "paths": [dir.join("Show.S01E02.mkv").to_string_lossy()],
            "active": 0
        }))
        .unwrap(),
    )
    .unwrap();
    let mut restored = Player::new(
        RecordingMpv::default(),
        queue_path.with_file_name("preferences.json"),
    );
    restored.initialize(Vec::new()).unwrap();
    assert_eq!(
        loaded(&restored)
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["Show.S01E02.mkv", "Show.S01E03.mkv"]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn keys_that_mpv_would_reject_send_nothing() {
    for action in [
        Action::Previous,
        Action::Next,
        Action::FrameStep { backwards: true },
        Action::FrameStep { backwards: false },
    ] {
        let mut p = player();
        p.dispatch(action).unwrap();
        assert!(
            p.transport.commands.is_empty(),
            "{:?}",
            p.transport.commands
        );
    }

    for (current, repeat, switches) in [(0, "no", true), (1, "no", false), (1, "inf", true)] {
        let mut p = player();
        p.state.idle_active = false;
        p.state.apply("loop-playlist", json!(repeat));
        let entries: Vec<Value> = (0..2)
            .map(|index| json!({"id": index + 1, "filename": "a.mkv", "current": index == current}))
            .collect();
        p.transport
            .properties
            .insert("playlist".into(), json!(entries));
        p.dispatch(Action::Next).unwrap();
        assert_eq!(
            has_command(&p.transport.commands, "playlist-next"),
            switches,
            "entry {current}, repeat {repeat}"
        );
    }
}

#[test]
fn next_updates_resume_before_switching_at_the_playback_boundaries() {
    for (position, duration, command) in [
        (9.0, 120.0, "delete-watch-later-config"),
        (10.0, 120.0, "write-watch-later-config"),
        (110.0, 120.0, "write-watch-later-config"),
        (111.0, 120.0, "delete-watch-later-config"),
        (60.0, 119.0, "delete-watch-later-config"),
    ] {
        let mut p = player();
        p.state.idle_active = false;
        set_position(&mut p, position, duration);
        p.dispatch(Action::Next).unwrap();
        assert_eq!(
            p.transport.commands,
            [json!([command]), json!(["playlist-next"])],
            "position {position}, duration {duration}"
        );
    }
}

#[test]
fn replace_saves_resume_then_loads_media_and_subtitles_in_order() {
    let mut p = player();
    set_position(&mut p, 600.0, 3600.0);
    p.dispatch(Action::OpenPaths {
        paths: vec!["film.mkv".into(), "next.mp4".into(), "captions.SRT".into()],
        append: false,
    })
    .unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["write-watch-later-config"]),
            json!(["loadfile", "film.mkv", "replace", -1, {"sub-files-add":"captions.SRT", "sid":"auto"}]),
            json!(["loadfile", "next.mp4", "append-play"]),
            json!(["set_property", "pause", false]),
        ]
    );
}

#[test]
fn append_and_subtitle_only_do_not_save_resume_or_unpause() {
    let mut p = player();
    p.state.idle_active = false;
    set_position(&mut p, 60.0, 180.0);
    p.dispatch(Action::OpenPaths {
        paths: vec!["film.mkv".into()],
        append: true,
    })
    .unwrap();
    p.dispatch(Action::OpenPaths {
        paths: vec!["captions.ass".into()],
        append: false,
    })
    .unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["loadfile", "film.mkv", "append-play"]),
            json!(["sub-add", "captions.ass", "select"])
        ]
    );
}

#[test]
fn zero_volume_migrates_once_and_native_preferences_win_on_restart() {
    let mut p = player();
    p.migrate(LegacyPreferences {
        volume: Some("0".into()),
        remaining: Some("1".into()),
        ..Default::default()
    })
    .unwrap();
    p.save().unwrap();
    assert_eq!(p.preferences.volume, 0.0);
    assert!(p.preferences.remaining);
    p.migrate(LegacyPreferences {
        volume: Some("80".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(p.preferences.volume, 0.0);
    let mut next = Player::new(RecordingMpv::default(), p.preferences_path.clone());
    next.migrate(LegacyPreferences {
        volume: Some("80".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(next.preferences.volume, 0.0);
    assert!(next.preferences.remaining);
    std::fs::remove_dir_all(p.preferences_path.parent().unwrap()).unwrap();
}

#[test]
fn invalid_legacy_appearance_falls_back_and_valid_settings_reapply_after_load() {
    let mut p = player();
    p.migrate(LegacyPreferences {
        subtitle_appearance: Some("{\"size\":-1}".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        p.preferences.subtitle_appearance,
        SubtitleAppearance::default()
    );
    let appearance = SubtitleAppearance {
        size: 60.0,
        color: "#FFE066".into(),
        ..Default::default()
    };
    p.dispatch(Action::SetSubtitleAppearance {
        value: appearance.clone(),
    })
    .unwrap();
    p.transport.commands.clear();
    p.event(json!({"event":"file-loaded"})).unwrap();
    assert!(p
        .transport
        .commands
        .contains(&json!(["set_property", "sub-font-size", 60.0])));
    p.save().unwrap();
    let next = Player::new(RecordingMpv::default(), p.preferences_path.clone());
    assert_eq!(next.preferences.subtitle_appearance, appearance);
    std::fs::remove_dir_all(p.preferences_path.parent().unwrap()).unwrap();
}

#[test]
fn retired_subtitle_font_falls_back_without_discarding_saved_appearance() {
    let mut p = player();
    let saved = json!({"font":"Consolas", "size":60.0, "outlineSize":3.0});
    p.migrate(LegacyPreferences {
        subtitle_appearance: Some(saved.to_string()),
        ..Default::default()
    })
    .unwrap();
    write_json(&p.preferences_path, &json!({"subtitleAppearance": saved})).unwrap();
    let reopened = Player::new(RecordingMpv::default(), p.preferences_path.clone());
    let expected = SubtitleAppearance {
        size: 60.0,
        outline_size: 3.0,
        ..Default::default()
    };
    assert_eq!(p.view().preferences.subtitle_appearance, expected);
    assert_eq!(reopened.view().preferences.subtitle_appearance, expected);
    std::fs::remove_dir_all(p.preferences_path.parent().unwrap()).unwrap();
}

#[test]
fn commands_fail_without_claiming_the_preference_was_applied() {
    let mut p = player();
    p.transport.fail = Some("set_property".into());
    assert!(p
        .dispatch(Action::SetSubtitleAppearance {
            value: SubtitleAppearance {
                size: 60.0,
                ..Default::default()
            }
        })
        .is_err());
    assert_eq!(p.preferences.subtitle_appearance.size, 42.0);
    assert!(p.dispatch(Action::SetVolume { value: 0.0 }).is_err());
    assert_eq!(p.preferences.volume, 100.0);
}

#[test]
fn volume_is_clamped_and_relative_changes_use_latest_native_state() {
    let mut p = player();
    p.dispatch(Action::SetVolume { value: 999.0 }).unwrap();
    assert_eq!(p.state.volume, 150.0);
    p.dispatch(Action::ChangeVolume { delta: -5.0 }).unwrap();
    p.dispatch(Action::ChangeVolume { delta: -5.0 }).unwrap();
    assert_eq!(p.state.volume, 140.0);
    assert!(p.dispatch(Action::SetVolume { value: f64::NAN }).is_err());
}

#[test]
fn changing_volume_only_unmutes_when_needed() {
    let mut p = player();
    p.dispatch(Action::SetVolume { value: 20.0 }).unwrap();
    p.state.mute = true;
    p.dispatch(Action::SetVolume { value: 30.0 }).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["set_property", "volume", 20.0]),
            json!(["set_property", "mute", false]),
            json!(["set_property", "volume", 30.0]),
        ]
    );
}

#[test]
fn migration_applies_preferences_even_when_the_first_save_fails() {
    let mut p = player();
    std::fs::create_dir_all(&p.preferences_path).unwrap();
    p.migrate(LegacyPreferences {
        volume: Some("25".into()),
        ..Default::default()
    })
    .unwrap();
    assert!(p.save().is_err());
    std::fs::remove_dir(&p.preferences_path).unwrap();
    p.save().unwrap();
    assert_eq!(p.state.volume, 25.0);
    std::fs::remove_file(&p.preferences_path).unwrap();
    std::fs::remove_dir(p.preferences_path.parent().unwrap()).unwrap();
}

#[test]
fn the_view_says_whether_mpv_has_a_video_output() {
    let mut p = player();
    assert!(OBSERVED.contains(&"vo-configured"));
    for (value, configured) in [(json!(true), true), (Value::Null, false)] {
        p.event(json!({"event":"property-change","name":"vo-configured","data":value}))
            .unwrap();
        assert_eq!(p.view().state.vo_configured, configured);
    }
}

#[test]
fn malformed_mpv_properties_are_normalized_at_the_boundary() {
    let mut p = player();
    for (name, value) in [
        ("duration", Value::Null),
        ("track-list", json!([{"id":"bad","type":"sub"}])),
        ("speed", json!(-2)),
        ("video-params", json!({"dw":0,"dh":2})),
    ] {
        p.event(json!({"event":"property-change","name":name,"data":value}))
            .unwrap();
    }
    assert_eq!(p.state.duration, 0.0);
    assert!(p.state.track_list.is_empty());
    assert_eq!(p.state.speed, 1.0);
    assert!(p.state.video_params.is_none());
    let revision = p.view().revision;
    p.event(json!({"event":"property-change","name":"future-property","data":3}))
        .unwrap();
    assert_eq!(p.view().revision, revision);
}

#[test]
fn a_video_recorded_on_its_side_has_an_upright_aspect() {
    let mut state = PlayerState::default();
    assert_eq!(state.recorded_aspect(), None);
    for (rotate, chosen, aspect) in [
        (0, 0, 2.0),
        (90, 0, 0.5),
        (180, 0, 2.0),
        (270, 0, 0.5),
        (90, 90, 2.0),
        (0, 90, 0.5),
        (0, 270, 0.5),
    ] {
        state.apply("video-rotate", json!(chosen));
        state.apply(
            "video-params",
            json!({"dw": 320, "dh": 160, "rotate": rotate}),
        );
        assert_eq!(state.recorded_aspect(), Some(aspect), "{rotate} {chosen}");
    }
    state.apply("video-rotate", json!(0));
    state.apply("video-params", json!({"dw": 320, "dh": 160}));
    assert_eq!(state.recorded_aspect(), Some(2.0));
}

#[test]
fn repeat_cycles_off_all_one_off() {
    let mut p = player();
    for (file, playlist) in [("no", "inf"), ("inf", "no"), ("no", "no")] {
        p.dispatch(Action::CycleRepeat).unwrap();
        assert_eq!(p.state.loop_file, json!(file));
        assert_eq!(p.state.loop_playlist, json!(playlist));
    }
}

#[test]
fn seeks_keep_exact_commit_and_replay_at_end_behavior() {
    let mut p = player();
    p.state.idle_active = false;
    p.state.duration = 120.0;
    p.state.time_pos = 120.0;
    p.dispatch(Action::TogglePause).unwrap();
    p.dispatch(Action::Seek {
        fraction: 2.0,
        exact: false,
    })
    .unwrap();
    p.dispatch(Action::Seek {
        fraction: 0.5,
        exact: true,
    })
    .unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["seek", 0, "absolute"]),
            json!(["set_property", "pause", false]),
            json!(["seek", 100.0, "absolute-percent+keyframes"]),
            json!(["seek", 50.0, "absolute-percent+exact"])
        ]
    );
}

#[test]
fn queue_speed_tracks_delay_and_notifications_preserve_controls() {
    let mut p = player();
    p.dispatch(Action::StepSpeed { direction: 1 }).unwrap();
    assert_eq!(p.state.speed, 1.25);
    assert_eq!(p.transport.properties["speed"], json!(1.25));
    assert_eq!(
        p.dispatch(Action::CycleTrack {
            track_type: TrackType::Sub
        })
        .unwrap()
        .as_deref(),
        Some("No subtitle tracks")
    );
    assert_eq!(
        p.dispatch(Action::ShiftSubtitles { delta: 0.1 })
            .unwrap()
            .as_deref(),
        Some("Subtitle delay +0.1s")
    );
    assert!(p
        .dispatch(Action::SelectTrack {
            track_type: TrackType::Video,
            id: Some(1)
        })
        .is_err());
    assert_eq!(
        p.event(json!({"event":"end-file","reason":"error"}))
            .unwrap()
            .as_deref(),
        Some("This file cannot be played")
    );
}

#[test]
fn shutdown_uses_the_same_resume_rule_as_file_switching() {
    let mut p = player();
    p.transport.properties.insert("time-pos".into(), json!(600));
    p.transport
        .properties
        .insert("duration".into(), json!(3600));
    p.shutdown();
    assert_eq!(
        p.transport.commands.last(),
        Some(&json!(["quit-watch-later"]))
    );
    p.transport.properties.insert("duration".into(), json!(60));
    p.shutdown();
    assert_eq!(p.transport.commands.last(), Some(&json!(["quit"])));
    assert!(p
        .transport
        .commands
        .contains(&json!(["delete-watch-later-config"])));
}

fn queue(current: usize, len: usize) -> std::sync::Arc<[QueueEntry]> {
    (0..len)
        .map(|id| QueueEntry {
            id: id as i64,
            filename: format!("{id}.wav"),
            title: None,
            current: Some(id == current),
        })
        .collect()
}

fn set_queue(p: &mut Player<RecordingMpv>, current: usize, len: usize) {
    let entries = queue(current, len);
    p.transport
        .properties
        .insert("playlist".into(), json!(entries));
    p.state.playlist = entries;
}

fn has_command(commands: &[Value], name: &str) -> bool {
    commands.iter().any(|command| command[0] == name)
}

#[test]
fn removing_current_queue_entry_saves_resume_from_live_position() {
    let mut p = player();
    set_position(&mut p, 60.0, 180.0);
    p.state.time_pos = 2.0;
    set_queue(&mut p, 0, 2);
    p.dispatch(Action::RemoveQueue { id: 0 }).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["write-watch-later-config"]),
            json!(["playlist-remove", 0]),
        ]
    );
}

#[test]
fn unavailable_playback_timing_keeps_the_existing_resume_point() {
    for (position, duration) in [(Value::Null, json!(180)), (json!(60), Value::Null)] {
        let mut p = player();
        set_queue(&mut p, 0, 2);
        p.transport.properties.insert("time-pos".into(), position);
        p.transport.properties.insert("duration".into(), duration);

        p.dispatch(Action::RemoveQueue { id: 0 }).unwrap();
        assert!(has_command(&p.transport.commands, "playlist-remove"));
        p.shutdown();
        assert_eq!(p.transport.commands.last(), Some(&json!(["quit"])));
        assert!(!has_command(
            &p.transport.commands,
            "write-watch-later-config"
        ));
        assert!(!has_command(
            &p.transport.commands,
            "delete-watch-later-config"
        ));
    }
}

#[test]
fn next_and_early_seeks_do_not_read_the_whole_queue() {
    let mut p = player();
    p.state.idle_active = false;
    set_queue(&mut p, 0, 3);
    p.dispatch(Action::Next).unwrap();
    assert!(has_command(&p.transport.commands, "playlist-next"));
    p.transport.fail = Some("seek".into());
    p.dispatch(Action::SeekBy { delta: 5.0 }).unwrap();
    assert!(p.early_seeks.is_some());
    assert!(!p.transport.reads.iter().any(|name| name == "playlist"));

    p.transport.commands.clear();
    set_queue(&mut p, 2, 3);
    p.dispatch(Action::Next).unwrap();
    assert!(!has_command(&p.transport.commands, "playlist-next"));
}

#[test]
fn selecting_another_entry_updates_resume_before_switching() {
    for (position, command) in [
        (60.0, "write-watch-later-config"),
        (175.0, "delete-watch-later-config"),
    ] {
        let mut p = player();
        p.state.idle_active = false;
        set_position(&mut p, position, 180.0);
        set_queue(&mut p, 0, 2);
        p.dispatch(Action::SelectQueue { id: 1 }).unwrap();
        assert_eq!(
            p.transport.commands,
            [json!([command]), json!(["playlist-play-index", 1])]
        );
    }
}

#[test]
fn selecting_the_current_entry_starts_it_only_when_nothing_plays() {
    for (idle, expected) in [
        (false, vec![]),
        (
            true,
            vec![
                json!(["playlist-play-index", 0]),
                json!(["set_property", "pause", false]),
            ],
        ),
    ] {
        let mut p = player();
        set_queue(&mut p, 0, 2);
        p.state.idle_active = idle;
        p.dispatch(Action::SelectQueue { id: 0 }).unwrap();
        assert_eq!(p.transport.commands, expected);
    }
}

#[test]
fn leaving_the_end_of_the_queue_plays_but_a_pause_is_kept() {
    let pause = Action::TogglePause;
    let step = Action::FrameStep { backwards: false };
    for (ended, chosen_pause, paused_after) in [
        (true, None, false),
        (false, None, true),
        (true, Some(pause), true),
        (true, Some(step), true),
    ] {
        for (action, current, position) in [
            (Action::SelectQueue { id: 0 }, 1, 200.0),
            (Action::Previous, 1, 2.0),
            (Action::Previous, 1, 200.0),
            (Action::Next, 0, 200.0),
        ] {
            let mut p = player();
            p.state.idle_active = false;
            p.set("pause", json!(false)).unwrap();
            if let Some(chosen) = chosen_pause.clone() {
                p.dispatch(chosen).unwrap();
            }
            p.transport.properties.insert("pause".into(), json!(true));
            p.event(json!({"event":"property-change","name":"pause","data":true}))
                .unwrap();
            set_queue(&mut p, current, 2);
            set_position(&mut p, position, 200.0);
            p.transport
                .properties
                .insert("eof-reached".into(), json!(ended));
            p.dispatch(action.clone()).unwrap();
            assert_eq!(
                p.state.pause, paused_after,
                "{action:?} ended: {ended} chosen: {chosen_pause:?}"
            );
        }
    }
}

#[test]
fn media_started_after_the_ended_entry_was_removed_plays_unless_paused() {
    let add = Action::OpenPaths {
        paths: vec!["next.wav".into()],
        append: true,
    };
    for chosen_pause in [false, true] {
        for action in [Action::SelectQueue { id: 0 }, add.clone()] {
            let mut p = player();
            p.state.idle_active = false;
            set_queue(&mut p, 1, 2);
            set_position(&mut p, 200.0, 200.0);
            p.set("pause", json!(chosen_pause)).unwrap();
            p.transport.properties.insert("pause".into(), json!(true));
            p.event(json!({"event":"property-change","name":"pause","data":true}))
                .unwrap();
            p.dispatch(Action::RemoveQueue { id: 1 }).unwrap();
            p.event(json!({"event":"property-change","name":"idle-active","data":true}))
                .unwrap();
            p.dispatch(action.clone()).unwrap();
            assert_eq!(p.state.pause, chosen_pause, "{action:?}");
        }
    }
}

#[test]
fn b2_ineligible_replace_removes_stale_resume_before_loading() {
    let mut p = player();
    set_position(&mut p, 175.0, 180.0);
    p.dispatch(Action::OpenPaths {
        paths: vec!["next.wav".into()],
        append: false,
    })
    .unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["delete-watch-later-config"]),
            json!(["loadfile", "next.wav", "replace"]),
            json!(["set_property", "pause", false]),
        ]
    );
}

#[test]
fn b3_previous_restarts_at_first_entry_when_repeat_is_off() {
    let mut p = player();
    p.state.idle_active = false;
    p.state.duration = 180.0;
    p.state.time_pos = 2.0;
    p.state.playlist = queue(0, 2);
    p.state.loop_playlist = json!("no");
    p.dispatch(Action::Previous).unwrap();
    assert_eq!(p.transport.commands, vec![json!(["seek", 0, "absolute"])]);
}

#[test]
fn b3_previous_wraps_at_first_entry_when_repeat_all_is_on() {
    let mut p = player();
    p.state.idle_active = false;
    set_position(&mut p, 2.0, 180.0);
    p.state.playlist = queue(0, 2);
    p.state.loop_playlist = json!("inf");
    p.dispatch(Action::Previous).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["delete-watch-later-config"]),
            json!(["playlist-prev"]),
        ]
    );
}

#[test]
fn b3_previous_navigates_from_a_later_entry_within_three_seconds() {
    let mut p = player();
    p.state.idle_active = false;
    set_position(&mut p, 2.0, 180.0);
    p.state.playlist = queue(1, 2);
    p.state.loop_playlist = json!("no");
    p.dispatch(Action::Previous).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["delete-watch-later-config"]),
            json!(["playlist-prev"]),
        ]
    );
}

#[test]
fn b3_previous_restarts_after_three_seconds_and_with_one_entry() {
    let mut p = player();
    p.state.idle_active = false;
    p.state.duration = 180.0;
    p.state.time_pos = 5.0;
    p.state.playlist = queue(1, 2);
    p.dispatch(Action::Previous).unwrap();
    assert_eq!(p.transport.commands, vec![json!(["seek", 0, "absolute"])]);

    let mut single = player();
    single.state.idle_active = false;
    single.state.duration = 180.0;
    single.state.time_pos = 2.0;
    single.state.playlist = queue(0, 1);
    single.dispatch(Action::Previous).unwrap();
    assert_eq!(
        single.transport.commands,
        vec![json!(["seek", 0, "absolute"])]
    );
}

#[test]
fn selecting_current_entry_does_not_erase_its_position() {
    let mut p = player();
    set_position(&mut p, 175.0, 180.0);
    set_queue(&mut p, 1, 2);
    p.dispatch(Action::SelectQueue { id: 1 }).unwrap();
    assert!(!has_command(
        &p.transport.commands,
        "delete-watch-later-config"
    ));
    assert!(!has_command(
        &p.transport.commands,
        "write-watch-later-config"
    ));
}

#[test]
fn missing_queue_id_does_not_touch_resume_or_playback() {
    let mut p = player();
    set_position(&mut p, 60.0, 180.0);
    set_queue(&mut p, 0, 2);
    p.dispatch(Action::SelectQueue { id: 9 }).unwrap();
    p.dispatch(Action::RemoveQueue { id: 9 }).unwrap();
    assert!(p.transport.commands.is_empty());
}

#[test]
fn queue_actions_resolve_ids_against_mpv_even_before_the_playlist_event() {
    let mut p = player();
    set_queue(&mut p, 0, 4);
    p.dispatch(Action::RemoveQueue { id: 1 }).unwrap();
    p.transport.properties.insert(
        "playlist".into(),
        json!([
            p.state.playlist[0],
            p.state.playlist[2],
            p.state.playlist[3]
        ]),
    );
    p.dispatch(Action::RemoveQueue { id: 2 }).unwrap();
    assert_eq!(
        p.transport.commands,
        [json!(["playlist-remove", 1]), json!(["playlist-remove", 1])]
    );
}

#[test]
fn picture_actions_explain_themselves_for_audio_media() {
    for (kinds, commands) in [
        (
            vec!["audio", "video"],
            vec![json!(["frame-step"]), json!(["screenshot"])],
        ),
        (vec![], vec![json!(["frame-step"]), json!(["screenshot"])]),
        (vec!["audio"], vec![]),
    ] {
        let mut p = player();
        p.state.idle_active = false;
        let tracks: Vec<_> = kinds
            .iter()
            .map(|kind| json!({"id": 1, "type": kind}))
            .collect();
        p.event(json!({"event":"property-change","name":"track-list","data":tracks}))
            .unwrap();
        let step = p.dispatch(Action::FrameStep { backwards: false }).unwrap();
        let shot = p.dispatch(Action::Screenshot).unwrap();
        assert_eq!(p.transport.commands, commands, "{kinds:?}");
        if commands.is_empty() {
            assert_eq!(step.as_deref(), Some("This media has no picture"));
            assert_eq!(shot, step);
        }
    }
    let mut idle = player();
    idle.event(
        json!({"event":"property-change","name":"track-list","data":[{"id": 1, "type": "audio"}]}),
    )
    .unwrap();
    assert_eq!(
        idle.dispatch(Action::FrameStep { backwards: false })
            .unwrap(),
        None
    );
    assert_eq!(idle.dispatch(Action::Screenshot).unwrap(), None);
    assert!(idle.transport.commands.is_empty());
}

#[test]
fn moving_a_duplicate_uses_live_ids_and_only_reorders_the_playlist() {
    let mut p = player();
    let mut entries = queue(1, 3).to_vec();
    entries[2].filename = entries[1].filename.clone();
    p.transport
        .properties
        .insert("playlist".into(), json!(entries));
    p.dispatch(Action::MoveQueue {
        id: entries[1].id,
        before: None,
    })
    .unwrap();
    p.dispatch(Action::MoveQueue {
        id: entries[0].id,
        before: Some(-1),
    })
    .unwrap();
    assert_eq!(p.transport.commands, [json!(["playlist-move", 1, 3])]);
}

#[test]
fn delay_buttons_step_by_a_tenth_without_drift_and_reset() {
    for (track, property) in [
        (DelayTrack::Audio, "audio-delay"),
        (DelayTrack::Subtitle, "sub-delay"),
    ] {
        let mut p = player();
        let mut adjust = |adjustment| {
            p.dispatch(Action::AdjustDelay { track, adjustment })
                .unwrap();
            p.transport.properties[property].clone()
        };
        adjust(Adjustment::Increase);
        adjust(Adjustment::Increase);
        assert_eq!(adjust(Adjustment::Increase), json!(0.3), "{property}");
        assert_eq!(adjust(Adjustment::Decrease), json!(0.2), "{property}");
        assert_eq!(adjust(Adjustment::Reset), json!(0.0), "{property}");
    }
}

#[test]
fn rotation_advances_from_the_live_angle_and_wraps() {
    let mut p = player();
    p.transport
        .properties
        .insert("video-rotate".into(), json!(180));
    for (reset, angle) in [(false, 270), (false, 0), (false, 90), (true, 0)] {
        p.dispatch(Action::RotateVideo { reset }).unwrap();
        assert_eq!(p.transport.properties["video-rotate"], json!(angle));
        assert_eq!(p.state.video_rotate, angle);
    }
}

#[test]
fn picture_and_subtitle_margin_actions_reach_mpv() {
    let mut p = player();
    for (action, property, value) in [
        (Action::SetFill { fill: true }, "panscan", json!(1.0)),
        (Action::SetFill { fill: false }, "panscan", json!(0.0)),
        (
            Action::SetAspectRatio {
                ratio: AspectRatio::Square,
            },
            "video-aspect-override",
            json!(1.0),
        ),
        (
            Action::SetAspectRatio {
                ratio: AspectRatio::Original,
            },
            "video-aspect-override",
            json!("no"),
        ),
        (
            Action::SetSubtitleMargin { value: 48.6 },
            "sub-margin-y",
            json!(49),
        ),
        (
            Action::SetSubtitleMargin { value: -5.0 },
            "sub-margin-y",
            json!(0),
        ),
    ] {
        p.dispatch(action.clone()).unwrap();
        assert_eq!(p.transport.properties[property], value, "{action:?}");
    }
    assert!(p
        .dispatch(Action::SetSubtitleMargin { value: f64::NAN })
        .is_err());
}

#[test]
fn speeds_that_cannot_play_are_rejected() {
    let mut p = player();
    for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(p.dispatch(Action::SetSpeed { value }).is_err(), "{value}");
    }
    assert!(p.transport.commands.is_empty());
    let notice = p.dispatch(Action::SetSpeed { value: 1.5 }).unwrap();
    assert_eq!(notice.as_deref(), Some("1.5×"));
    assert_eq!(p.state.speed, 1.5);
}

#[test]
fn a_screenshot_needs_open_media() {
    let mut p = player();
    assert_eq!(p.dispatch(Action::Screenshot).unwrap(), None);
    assert!(p.transport.commands.is_empty());
    p.state.idle_active = false;
    assert!(p.dispatch(Action::Screenshot).unwrap().is_some());
    assert_eq!(p.transport.commands, [json!(["screenshot"])]);
}

#[test]
fn opening_a_playlist_stops_playback_only_when_some_media_is_available() {
    let mut p = player();
    let directory = p.preferences_path.parent().unwrap().to_owned();
    std::fs::create_dir_all(&directory).unwrap();
    let missing = directory.join("missing.mkv");
    let available = directory.join("available.mkv");
    std::fs::write(&available, "").unwrap();
    write_json(
        &directory.join("playlists.json"),
        &json!({
            "Offline": {"paths": [&missing], "active": 0},
            "Mixed": {"paths": [&missing, &available], "active": 0},
        }),
    )
    .unwrap();
    for name in ["Offline", "Unknown"] {
        assert!(p
            .dispatch(Action::OpenPlaylist { name: name.into() })
            .is_err());
    }
    assert!(p.transport.commands.is_empty());

    p.transport.properties.insert("playlist".into(), json!([]));
    p.dispatch(Action::OpenPlaylist {
        name: "Mixed".into(),
    })
    .unwrap();
    assert_eq!(
        p.transport.commands,
        [
            json!(["stop"]),
            json!(["loadfile", available, "append"]),
            json!(["playlist-play-index", 0]),
            json!(["set_property", "pause", false]),
        ]
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn restart_uses_saved_order_and_active_occurrence_after_missing_paths() {
    let mut p = player();
    let directory = p.preferences_path.parent().unwrap().to_owned();
    std::fs::create_dir_all(&directory).unwrap();
    let existing = directory.join("video.mkv");
    let missing = directory.join("missing.mkv");
    let folder = directory.join("folder");
    std::fs::write(&existing, "").unwrap();
    std::fs::create_dir(&folder).unwrap();
    let mut entries = queue(2, 4).to_vec();
    for (entry, path) in entries
        .iter_mut()
        .zip([&existing, &missing, &existing, &folder])
    {
        entry.filename = path.to_string_lossy().into_owned();
    }
    p.transport
        .properties
        .insert("playlist".into(), json!(entries));
    p.event(json!({"event": "property-change", "name": "playlist", "data": entries}))
        .unwrap();
    p.save().unwrap();
    let mut restarted = Player::new(RecordingMpv::default(), p.preferences_path.clone());
    restarted.initialize(vec![]).unwrap();
    assert!(restarted.transport.commands.ends_with(&[
        json!(["loadfile", existing, "append"]),
        json!(["loadfile", existing, "append"]),
        json!(["loadfile", folder, "append"]),
        json!(["playlist-play-index", 1]),
        json!(["set_property", "pause", false]),
    ]));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn startup_keeps_the_saved_queue_while_media_is_offline() {
    let p = player();
    let queue_path = p.preferences_path.with_file_name("queue.json");
    let media = queue_path.with_file_name("offline.mkv");
    let saved = json!({"paths": [&media], "active": 0});
    write_json(&queue_path, &saved).unwrap();
    let mut transport = RecordingMpv::default();
    transport.properties.insert("playlist".into(), json!([]));
    let mut offline = Player::new(transport, p.preferences_path.clone());
    offline.initialize(vec![]).unwrap();
    offline
        .event(json!({"event":"property-change","name":"playlist","data":[]}))
        .unwrap();
    offline.save().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&queue_path).unwrap()).unwrap(),
        saved
    );

    std::fs::write(&media, "").unwrap();
    let mut online = Player::new(RecordingMpv::default(), p.preferences_path);
    online.initialize(vec![]).unwrap();
    assert!(online
        .transport
        .commands
        .contains(&json!(["loadfile", media, "append"])));
    std::fs::remove_dir_all(queue_path.parent().unwrap()).unwrap();
}

#[test]
fn expanding_a_fallback_folder_preserves_offline_entries_until_a_queue_edit() {
    let initial = player();
    let queue_path = initial.preferences_path.with_file_name("queue.json");
    let folder = queue_path.with_file_name("fallback");
    std::fs::create_dir_all(&folder).unwrap();
    let saved = json!({"paths": [queue_path.with_file_name("offline.mkv"), &folder], "active": 0});
    write_json(&queue_path, &saved).unwrap();

    let mut restored = Player::new(RecordingMpv::default(), initial.preferences_path);
    restored.initialize(vec![]).unwrap();
    let mut entries = queue(0, 1).to_vec();
    entries[0].filename = folder.join("clip.mkv").to_str().unwrap().into();
    restored
        .transport
        .properties
        .insert("playlist".into(), json!(entries));
    restored
        .event(json!({"event":"property-change","name":"playlist","data":entries}))
        .unwrap();
    restored.save().unwrap();
    let read_queue =
        || serde_json::from_slice::<Value>(&std::fs::read(&queue_path).unwrap()).unwrap();
    assert_eq!(read_queue(), saved);

    restored
        .dispatch(Action::RemoveQueue { id: entries[0].id })
        .unwrap();
    restored
        .transport
        .properties
        .insert("playlist".into(), json!([]));
    restored.save().unwrap();
    assert_eq!(read_queue()["paths"], json!([]));
    std::fs::remove_dir_all(queue_path.parent().unwrap()).unwrap();
}

#[test]
fn protected_queue_waits_for_the_replacement_to_load() {
    let initial = player();
    let queue_path = initial.preferences_path.with_file_name("queue.json");
    let saved = json!({"paths": [queue_path.with_file_name("offline.mkv")], "active": 0});
    write_json(&queue_path, &saved).unwrap();
    let mut restored = Player::new(RecordingMpv::default(), initial.preferences_path);
    restored.initialize(vec![]).unwrap();
    let open = |path: &std::path::Path| Action::OpenPaths {
        paths: vec![path.to_string_lossy().into_owned()],
        append: false,
    };
    let read_queue =
        || serde_json::from_slice::<Value>(&std::fs::read(&queue_path).unwrap()).unwrap();

    let mut entry = queue(0, 1)[0].clone();
    let corrupt = queue_path.with_file_name("bad.mkv");
    entry.filename = corrupt.to_string_lossy().into_owned();
    restored
        .transport
        .properties
        .insert("playlist".into(), json!([entry]));
    restored.dispatch(open(&corrupt)).unwrap();
    restored
        .event(json!({"event":"end-file","reason":"error","playlist_entry_id": entry.id}))
        .unwrap();
    restored.save().unwrap();
    assert_eq!(read_queue(), saved);

    let old_id = entry.id;
    let replacement = queue_path.with_file_name("folder");
    entry.id += 1;
    entry.filename = replacement.to_string_lossy().into_owned();
    restored
        .transport
        .properties
        .insert("playlist".into(), json!([entry]));
    restored.dispatch(open(&replacement)).unwrap();
    restored
        .event(json!({"event":"start-file","playlist_entry_id":old_id}))
        .unwrap();
    restored.event(json!({"event":"file-loaded"})).unwrap();
    restored.save().unwrap();
    assert_eq!(read_queue(), saved);

    let child = replacement.join("clip.mkv");
    let first_child_id = entry.id + 1;
    restored.event(json!({"event":"end-file","reason":"redirect","playlist_entry_id":entry.id,"playlist_insert_id":first_child_id,"playlist_insert_num_entries":1})).unwrap();
    entry.id = first_child_id;
    entry.filename = child.to_string_lossy().into_owned();
    restored
        .transport
        .properties
        .insert("playlist".into(), json!([entry]));
    restored
        .event(json!({"event":"start-file","playlist_entry_id":entry.id}))
        .unwrap();
    restored.event(json!({"event":"file-loaded"})).unwrap();
    restored.save().unwrap();
    assert_eq!(read_queue(), json!({"paths": [&child], "active": 0}));
    std::fs::remove_dir_all(queue_path.parent().unwrap()).unwrap();
}

#[test]
fn a_file_opened_at_startup_replaces_the_saved_queue_only_after_it_loads() {
    for loaded in [false, true] {
        let initial = player();
        let queue_path = initial.preferences_path.with_file_name("queue.json");
        let saved = json!({"paths": [queue_path.with_file_name("offline.mkv")], "active": 0});
        write_json(&queue_path, &saved).unwrap();
        let opened = queue_path.with_file_name("opened.mkv");
        let opened = opened.to_str().unwrap();
        let mut entry = queue(0, 1)[0].clone();
        entry.filename = opened.into();
        let mut transport = RecordingMpv::default();
        transport
            .properties
            .insert("playlist".into(), json!([entry]));
        let mut p = Player::new(transport, initial.preferences_path);
        p.initialize(vec![opened.into()]).unwrap();
        p.event(json!({"event":"property-change","name":"playlist","data":[entry]}))
            .unwrap();
        p.event(json!({"event":"start-file","playlist_entry_id":entry.id}))
            .unwrap();
        p.event(if loaded {
            json!({"event":"file-loaded"})
        } else {
            json!({"event":"end-file","reason":"error","playlist_entry_id":entry.id})
        })
        .unwrap();
        p.save().unwrap();
        let kept: Value = serde_json::from_slice(&std::fs::read(&queue_path).unwrap()).unwrap();
        let expected = if loaded {
            json!({"paths": [opened], "active": 0})
        } else {
            saved
        };
        assert_eq!(kept, expected, "loaded: {loaded}");
        std::fs::remove_dir_all(queue_path.parent().unwrap()).unwrap();
    }
}

#[test]
fn a_second_replacement_must_load_before_it_can_replace_the_saved_queue() {
    let initial = player();
    let queue_path = initial.preferences_path.with_file_name("queue.json");
    let saved = json!({"paths": [queue_path.with_file_name("offline.mkv")], "active": 0});
    write_json(&queue_path, &saved).unwrap();
    let mut restored = Player::new(RecordingMpv::default(), initial.preferences_path);
    restored.initialize(vec![]).unwrap();

    for (id, filename, loaded) in [(1, "good.mkv", true), (2, "bad.mkv", false)] {
        let mut entry = queue(0, 1)[0].clone();
        entry.id = id;
        entry.filename = queue_path.with_file_name(filename).to_str().unwrap().into();
        entry.current = loaded.then_some(true);
        restored
            .transport
            .properties
            .insert("playlist".into(), json!([entry]));
        restored
            .dispatch(Action::OpenPaths {
                paths: vec![entry.filename],
                append: false,
            })
            .unwrap();
        restored
            .event(json!({"event":"start-file","playlist_entry_id":id}))
            .unwrap();
        if loaded {
            restored.event(json!({"event":"file-loaded"})).unwrap();
        } else {
            restored
                .event(json!({"event":"end-file","reason":"error","playlist_entry_id":id}))
                .unwrap();
        }
    }

    restored.save().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&queue_path).unwrap()).unwrap(),
        saved
    );
    std::fs::remove_dir_all(queue_path.parent().unwrap()).unwrap();
}

#[test]
fn named_playlist_writes_keep_changes_from_other_windows() {
    let mut first = player();
    let mut second = Player::new(RecordingMpv::default(), first.preferences_path.clone());
    for (window, name) in [(&mut first, "First"), (&mut second, "Second")] {
        window
            .transport
            .properties
            .insert("playlist".into(), json!(queue(0, 1)));
        window
            .dispatch(Action::SavePlaylist { name: name.into() })
            .unwrap();
    }
    let reopened = Player::new(RecordingMpv::default(), first.preferences_path.clone());
    assert_eq!(&*reopened.view().saved_playlists, &["First", "Second"]);
    first
        .dispatch(Action::RemovePlaylist {
            name: "First".into(),
        })
        .unwrap();
    let reopened = Player::new(RecordingMpv::default(), first.preferences_path.clone());
    assert_eq!(&*reopened.view().saved_playlists, &["Second"]);
    std::fs::remove_dir_all(first.preferences_path.parent().unwrap()).unwrap();
}

#[test]
fn playlist_export_keeps_utf8_paths_order_duplicates_and_urls() {
    let mut p = player();
    let directory = p.preferences_path.parent().unwrap().to_owned();
    let mut entries = queue(0, 3).to_vec();
    let media = directory.join("# 媒体.mkv");
    entries[0].filename = media.to_string_lossy().into_owned();
    entries[1].filename = "https://example.test/video.mkv".into();
    entries[2].filename = entries[0].filename.clone();
    p.transport
        .properties
        .insert("playlist".into(), json!(entries));
    p.dispatch(Action::SavePlaylist {
        name: " Film ".into(),
    })
    .unwrap();
    assert_eq!(&*p.view().saved_playlists, &["Film"]);
    let destination = directory.join("exports").join("film.m3u8");
    let mut restarted = Player::new(RecordingMpv::default(), p.preferences_path.clone());
    restarted
        .export_playlist(Some("Film"), &destination)
        .unwrap();
    let expected = "#EXTM3U\n./../# 媒体.mkv\nhttps://example.test/video.mkv\n./../# 媒体.mkv\n";
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), expected);
    entries[1].filename.push_str("\n#INJECTED");
    restarted
        .transport
        .properties
        .insert("playlist".into(), json!(entries));
    assert!(restarted.export_playlist(None, &destination).is_err());
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), expected);
    restarted
        .dispatch(Action::RemovePlaylist {
            name: "Film".into(),
        })
        .unwrap();
    assert!(
        Player::new(RecordingMpv::default(), p.preferences_path.clone())
            .view()
            .saved_playlists
            .is_empty()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn failed_resume_persistence_aborts_every_explicit_switch() {
    type Exercise = Box<dyn FnOnce(&mut Player<RecordingMpv>)>;
    let cases: Vec<(&str, Exercise)> = vec![
        (
            "write-watch-later-config",
            Box::new(|p: &mut Player<RecordingMpv>| {
                p.state.idle_active = false;
                set_position(p, 60.0, 180.0);
                assert!(p.dispatch(Action::Next).is_err());
                assert!(!has_command(&p.transport.commands, "playlist-next"));
            }),
        ),
        (
            "delete-watch-later-config",
            Box::new(|p: &mut Player<RecordingMpv>| {
                set_position(p, 175.0, 180.0);
                assert!(p
                    .dispatch(Action::OpenPaths {
                        paths: vec!["next.wav".into()],
                        append: false,
                    })
                    .is_err());
                assert!(!has_command(&p.transport.commands, "loadfile"));
            }),
        ),
        (
            "write-watch-later-config",
            Box::new(|p: &mut Player<RecordingMpv>| {
                set_position(p, 60.0, 180.0);
                set_queue(p, 0, 2);
                assert!(p.dispatch(Action::SelectQueue { id: 1 }).is_err());
                assert!(!has_command(&p.transport.commands, "set_property"));
            }),
        ),
        (
            "delete-watch-later-config",
            Box::new(|p: &mut Player<RecordingMpv>| {
                p.state.idle_active = false;
                set_position(p, 2.0, 180.0);
                p.state.playlist = queue(1, 2);
                assert!(p.dispatch(Action::Previous).is_err());
                assert!(!has_command(&p.transport.commands, "playlist-prev"));
            }),
        ),
    ];

    for (fail_command, exercise) in cases {
        let mut p = player();
        p.transport.fail = Some(fail_command.into());
        exercise(&mut p);
    }
}

#[test]
fn playback_events_and_actions_publish_newer_snapshots() {
    let mut p = player();
    let initial = p.view().revision;
    p.event(json!({"event":"property-change","name":"time-pos","data":1.0}))
        .unwrap();
    let progress = p.view().revision;
    assert!(progress > initial);
    p.dispatch(Action::ToggleRemaining).unwrap();
    assert!(p.view().revision > progress);
}

#[test]
fn relative_actions_start_from_the_live_value_when_an_older_event_arrives_late() {
    let mut p = player();
    p.state.idle_active = false;
    let late = |p: &mut Player<RecordingMpv>, name: &str, data: Value| {
        p.event(json!({"event":"property-change","name":name,"data":data}))
            .unwrap();
    };
    for _ in 0..3 {
        p.dispatch(Action::ChangeVolume { delta: 5.0 }).unwrap();
        late(&mut p, "volume", json!(100.0));
    }
    p.dispatch(Action::ToggleMute).unwrap();
    late(&mut p, "mute", json!(false));
    p.dispatch(Action::ToggleMute).unwrap();
    p.dispatch(Action::TogglePause).unwrap();
    late(&mut p, "pause", json!(true));
    p.dispatch(Action::TogglePause).unwrap();
    p.dispatch(Action::StepSpeed { direction: 1 }).unwrap();
    late(&mut p, "speed", json!(1.0));
    p.dispatch(Action::StepSpeed { direction: 1 }).unwrap();
    let properties = &p.transport.properties;
    assert_eq!(properties["volume"], json!(115.0));
    assert_eq!(properties["mute"], json!(false));
    assert_eq!(properties["pause"], json!(true));
    assert_eq!(properties["speed"], json!(1.5));
}

#[test]
fn pausing_sends_one_command_that_toggles_the_live_value() {
    let mut p = player();
    p.state.idle_active = false;
    set_position(&mut p, 60.0, 120.0);
    p.state.pause = false;
    p.transport.properties.insert("pause".into(), json!(false));
    p.dispatch(Action::TogglePause).unwrap();
    assert_eq!(p.transport.commands, [json!(["cycle", "pause"])]);
    assert!(p.view().state.pause);
    p.transport.properties.insert("pause".into(), json!(false));
    p.state.pause = true;
    p.dispatch(Action::TogglePause).unwrap();
    assert!(p.view().state.pause);
    p.transport.properties.insert("pause".into(), json!(false));
    p.state.pause = false;
    p.transport.fail = Some("cycle".into());
    assert!(p.dispatch(Action::TogglePause).is_err());
    assert!(!p.view().state.pause);
}

#[test]
fn playing_right_after_a_seek_starts_over_only_at_the_end() {
    let end = || Action::Seek {
        fraction: 1.0,
        exact: true,
    };
    let half = || Action::Jump { fraction: 0.5 };
    let back = || Action::SeekBy { delta: -10.0 };
    let forward = || Action::SeekBy { delta: 10.0 };
    for (start, seeks, live, duration, starts_over) in [
        (600.0, vec![end()], 3600.0, 3600.0, true),
        (600.0, vec![half(), end()], 3600.0, 3600.0, true),
        (3600.0, vec![back(), forward()], 3600.0, 3600.0, true),
        (600.0, vec![end(), back()], 3600.0, 3600.0, false),
        (600.0, vec![end(), half()], 3600.0, 3600.0, false),
        (600.0, vec![end(), half(), forward()], 3600.0, 3600.0, false),
        (600.0, vec![end()], 3600.0, 5000.0, false),
    ] {
        let mut p = player();
        p.state.idle_active = false;
        set_position(&mut p, start, 3600.0);
        p.state.pause = true;
        let properties = &mut p.transport.properties;
        properties.insert("pause".into(), json!(true));
        properties.insert("time-pos".into(), json!(live));
        properties.insert("duration".into(), json!(duration));
        for seek in seeks {
            p.dispatch(seek).unwrap();
        }
        p.transport.commands.clear();
        p.dispatch(Action::TogglePause).unwrap();
        let restart = json!(["seek", 0, "absolute"]);
        assert_eq!(p.transport.commands.contains(&restart), starts_over);
        assert!(!p.view().state.pause);
    }
}

#[test]
fn playing_after_the_last_frame_starts_over_when_the_duration_is_longer() {
    for (seeks, starts_over) in [
        (vec![], true),
        (vec![Action::SeekBy { delta: 10.0 }], true),
        (vec![Action::SeekBy { delta: -5.0 }], false),
        (vec![Action::Jump { fraction: 0.5 }], false),
        (
            vec![Action::Seek {
                fraction: 0.5,
                exact: true,
            }],
            false,
        ),
    ] {
        let mut p = player();
        p.state.idle_active = false;
        set_position(&mut p, 18.0, 20.0);
        for (name, value) in [("pause", true), ("eof-reached", true)] {
            p.transport.properties.insert(name.into(), json!(value));
            p.event(json!({"event":"property-change","name":name,"data":value}))
                .unwrap();
        }
        for seek in &seeks {
            p.dispatch(seek.clone()).unwrap();
        }
        p.transport.commands.clear();
        p.dispatch(Action::TogglePause).unwrap();
        let restart = json!(["seek", 0, "absolute"]);
        assert_eq!(
            p.transport.commands.contains(&restart),
            starts_over,
            "{seeks:?}"
        );
        assert_eq!(p.transport.properties["pause"], json!(false), "{seeks:?}");
        assert!(!p.view().state.pause);
        assert!(!p.view().state.eof_reached);
    }
}

#[test]
fn a_stale_end_does_not_restart_playback() {
    for live in [Some(json!(false)), None] {
        let mut p = player();
        p.state.idle_active = false;
        set_position(&mut p, 10.0, 20.0);
        p.state.eof_reached = true;
        p.transport.properties.insert("pause".into(), json!(true));
        match live {
            Some(live) => {
                p.transport.properties.insert("eof-reached".into(), live);
            }
            None => p.transport.unavailable = vec!["eof-reached"],
        }
        p.dispatch(Action::TogglePause).unwrap();
        assert_eq!(
            p.transport.commands,
            [json!(["set_property", "pause", false])]
        );
    }
}

#[test]
fn seeking_while_a_file_loads_reports_no_failure() {
    let mut p = player();
    p.state.idle_active = false;
    p.state.time_pos = 600.0;
    p.state.playlist = queue(0, 1);
    p.transport.fail = Some("seek".into());
    p.transport.unavailable = vec!["time-pos"];
    for action in [
        Action::Previous,
        Action::SeekBy { delta: 5.0 },
        Action::Seek {
            fraction: 0.5,
            exact: true,
        },
    ] {
        assert_eq!(p.dispatch(action), Ok(None));
    }
    p.transport.unavailable = vec!["idle-active"];
    assert!(p.dispatch(Action::SeekBy { delta: 5.0 }).is_err());
}

#[test]
fn a_seek_made_while_a_file_loads_happens_when_playback_starts() {
    let restart = || json!({"event":"playback-restart"});
    let loading = || {
        let mut p = player();
        p.state.idle_active = false;
        set_queue(&mut p, 0, 2);
        p.transport.fail = Some("seek".into());
        for fraction in [0.2, 0.5] {
            let action = Action::Seek {
                fraction,
                exact: true,
            };
            assert_eq!(p.dispatch(action), Ok(None));
        }
        assert_eq!(p.dispatch(Action::SeekBy { delta: 5.0 }), Ok(None));
        p.event(restart()).unwrap();
        p
    };
    let ended = |id: i64| json!({"event":"end-file","reason":"error","playlist_entry_id":id});

    let mut p = loading();
    p.event(ended(9)).unwrap();
    p.transport.fail = None;
    p.event(restart()).unwrap();
    p.event(restart()).unwrap();
    assert_eq!(
        p.transport.commands,
        [
            json!(["seek", 50.0, "absolute-percent+exact"]),
            json!(["seek", 5.0, "relative+exact"])
        ]
    );

    let mut another_entry = loading();
    set_queue(&mut another_entry, 1, 2);
    let mut failed = loading();
    failed.event(ended(0)).unwrap();
    let mut restarted = loading();
    restarted.dispatch(Action::Previous).unwrap();
    for mut p in [another_entry, failed, restarted] {
        p.transport.fail = None;
        p.event(restart()).unwrap();
        assert!(!has_command(&p.transport.commands, "seek"));
    }
}

#[test]
fn previous_ignores_the_position_of_the_file_before_the_one_that_is_loading() {
    let mut p = player();
    p.state.idle_active = false;
    p.state.time_pos = 600.0;
    p.state.playlist = queue(1, 2);
    p.transport.unavailable = vec!["time-pos"];
    p.dispatch(Action::Previous).unwrap();
    assert!(has_command(&p.transport.commands, "playlist-prev"));
}

#[test]
fn seeking_without_a_known_duration_keeps_the_position() {
    let mut p = player();
    p.state.idle_active = false;
    p.state.time_pos = 30.0;
    assert_eq!(
        p.dispatch(Action::SeekBy { delta: 5.0 }),
        Ok(Some("0:35".into()))
    );
    assert_eq!(p.state.time_pos, 35.0);
}

#[test]
fn many_files_join_the_queue_in_one_command_and_fall_back_to_single_loads() {
    let folder = std::env::temp_dir();
    let paths: Vec<String> = (0..50)
        .map(|index| {
            folder
                .join(format!("#{index} 媒体.mkv"))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let open = |p: &mut Player<RecordingMpv>, paths: &[String], append: bool| {
        p.dispatch(Action::OpenPaths {
            paths: paths.to_vec(),
            append,
        })
        .unwrap();
        p.transport
            .commands
            .iter()
            .filter(|command| command[0] == "loadfile")
            .count()
    };
    let mut p = player();
    assert_eq!(open(&mut p, &paths, true), 0);
    assert_eq!(
        p.transport.lists,
        [format!("#EXTM3U\n{}\n", paths.join("\n"))]
    );
    let list = p.transport.commands[0][1].as_str().unwrap();
    assert!(!Path::new(list).exists());

    let mut replaced = player();
    assert_eq!(open(&mut replaced, &paths, false), 1);
    assert_eq!(replaced.transport.commands[0][1], json!(paths[0]));
    assert_eq!(replaced.transport.lists[0].lines().count(), 50);

    let mut refused = player();
    refused.transport.fail = Some("loadlist".into());
    assert_eq!(open(&mut refused, &paths, true), 50);

    let mut relative = paths.clone();
    relative[7] = "relative.mkv".into();
    assert_eq!(open(&mut player(), &relative, true), 50);
}

#[test]
fn subtitles_without_media_explain_what_to_do() {
    let mut p = player();
    p.transport.fail = Some("sub-add".into());
    assert_eq!(
        p.dispatch(Action::OpenPaths {
            paths: vec!["captions.srt".into()],
            append: false,
        }),
        Err("Open a video before you add subtitles".into())
    );
}

#[test]
fn repeated_property_values_publish_nothing_and_leave_preferences_clean() {
    let mut p = player();
    p.dispatch(Action::SetVolume { value: 40.0 }).unwrap();
    p.save().unwrap();
    let revision = p.revision();
    for (name, data) in [("volume", json!(40.0)), ("mute", json!(false))] {
        p.event(json!({"event":"property-change","name":name,"data":data}))
            .unwrap();
    }
    assert_eq!(p.revision(), revision);
    assert!(!p.dirty);
    std::fs::remove_dir_all(p.preferences_path.parent().unwrap()).unwrap();
}

#[test]
fn folders_add_only_video_and_audio_to_the_queue() {
    for opened in [vec![], vec!["folder".to_string()]] {
        let mut p = player();
        p.initialize(opened.clone()).unwrap();
        let filter = json!(["set_property", "directory-filter-types", "video,audio"]);
        let commands = &p.transport.commands;
        let filtered = commands.iter().position(|command| *command == filter);
        let loaded = commands.iter().position(|command| command[0] == "loadfile");
        assert!(filtered.is_some(), "{opened:?}");
        assert!(loaded.is_none() || filtered < loaded, "{opened:?}");
    }
}
