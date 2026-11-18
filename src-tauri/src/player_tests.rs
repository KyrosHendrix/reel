use super::*;
use std::collections::HashMap;

#[derive(Default)]
struct RecordingMpv {
    commands: Vec<Value>,
    properties: HashMap<String, Value>,
    fail: Option<String>,
}
impl Transport for RecordingMpv {
    fn request(&mut self, command: Value) -> Result<Value, String> {
        self.commands.push(command.clone());
        if self.fail.as_deref() == command[0].as_str() {
            return Err("mpv rejected command".into());
        }
        if command[0] == "get_property" {
            return Ok(self
                .properties
                .get(command[1].as_str().unwrap())
                .cloned()
                .unwrap_or(Value::Null));
        }
        if command[0] == "set_property" {
            self.properties
                .insert(command[1].as_str().unwrap().into(), command[2].clone());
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
fn resume_boundaries_match_the_original_contract() {
    for (p, d, expected) in [
        (600.0, 3600.0, true),
        (4.0, 3600.0, false),
        (3595.0, 3600.0, false),
        (30.0, 60.0, false),
        (0.0, 0.0, false),
        (10.0, 120.0, true),
        (110.0, 120.0, true),
    ] {
        assert_eq!(should_resume(Some(p), Some(d)), expected);
    }
    assert!(!should_resume(None, Some(3600.0)));
    assert!(!should_resume(Some(600.0), None));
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
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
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
    let temporary = p.preferences_path.with_extension("json.tmp");
    std::fs::create_dir_all(&temporary).unwrap();
    p.migrate(LegacyPreferences {
        volume: Some("25".into()),
        ..Default::default()
    })
    .unwrap();
    assert!(p.save().is_err());
    std::fs::remove_dir(&temporary).unwrap();
    p.save().unwrap();
    assert_eq!(p.state.volume, 25.0);
    std::fs::remove_file(&p.preferences_path).unwrap();
    std::fs::remove_dir(p.preferences_path.parent().unwrap()).unwrap();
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
    assert_eq!(p.transport.commands.len(), 1);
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

#[test]
fn subtitle_margin_uses_the_integer_node_required_by_mpv() {
    let mut p = player();
    p.dispatch(Action::SetSubtitleMargin { value: 36.0 })
        .unwrap();
    assert_eq!(
        p.transport.commands,
        vec![json!(["set_property", "sub-margin-y", 36])]
    );
}

// ---- Playback-correctness regressions (B1, B2, B3) -------------------------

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
            json!(["get_property", "playlist"]),
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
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
fn b1_next_persists_resume_before_switching() {
    let mut p = player();
    set_position(&mut p, 60.0, 180.0);
    p.dispatch(Action::Next).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
            json!(["write-watch-later-config"]),
            json!(["playlist-next"]),
        ]
    );
}

#[test]
fn b1_next_removes_stale_resume_when_position_ineligible() {
    let mut p = player();
    set_position(&mut p, 175.0, 180.0);
    p.dispatch(Action::Next).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
            json!(["delete-watch-later-config"]),
            json!(["playlist-next"]),
        ]
    );
}

#[test]
fn b1_select_queue_persists_resume_before_switching() {
    let mut p = player();
    set_position(&mut p, 60.0, 180.0);
    set_queue(&mut p, 0, 2);
    p.dispatch(Action::SelectQueue { id: 1 }).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["get_property", "playlist"]),
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
            json!(["write-watch-later-config"]),
            json!(["set_property", "playlist-pos", 1]),
        ]
    );
}

#[test]
fn b1_select_queue_removes_stale_resume_when_position_ineligible() {
    let mut p = player();
    set_position(&mut p, 175.0, 180.0);
    set_queue(&mut p, 0, 2);
    p.dispatch(Action::SelectQueue { id: 1 }).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["get_property", "playlist"]),
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
            json!(["delete-watch-later-config"]),
            json!(["set_property", "playlist-pos", 1]),
        ]
    );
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
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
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
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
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
            json!(["get_property", "time-pos"]),
            json!(["get_property", "duration"]),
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
    p.state.duration = 180.0;
    p.state.time_pos = 175.0;
    set_queue(&mut p, 1, 2);
    p.dispatch(Action::SelectQueue { id: 1 }).unwrap();
    assert!(!has_command(
        &p.transport.commands,
        "write-watch-later-config"
    ));
    assert!(!has_command(
        &p.transport.commands,
        "delete-watch-later-config"
    ));
    assert_eq!(
        p.transport.commands,
        vec![
            json!(["get_property", "playlist"]),
            json!(["set_property", "playlist-pos", 1]),
        ]
    );
}

#[test]
fn missing_queue_id_does_not_touch_resume_or_playback() {
    let mut p = player();
    p.state.duration = 180.0;
    p.state.time_pos = 60.0;
    set_queue(&mut p, 0, 2);
    p.dispatch(Action::SelectQueue { id: 9 }).unwrap();
    p.dispatch(Action::RemoveQueue { id: 9 }).unwrap();
    assert_eq!(
        p.transport.commands,
        vec![json!(["get_property", "playlist"]); 2]
    );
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
        vec![
            json!(["get_property", "playlist"]),
            json!(["playlist-remove", 1]),
            json!(["get_property", "playlist"]),
            json!(["playlist-remove", 1]),
        ]
    );
}

#[test]
fn failed_resume_persistence_aborts_every_explicit_switch() {
    let cases: Vec<(&str, Box<dyn FnOnce(&mut Player<RecordingMpv>)>)> = vec![
        (
            "write-watch-later-config",
            Box::new(|p: &mut Player<RecordingMpv>| {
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
fn revision_accessor_tracks_view_revision_without_building_a_view() {
    let mut p = player();
    assert_eq!(p.revision(), p.view().revision);
    p.event(json!({"event":"property-change","name":"time-pos","data":1.0}))
        .unwrap();
    assert_eq!(p.revision(), 1);
    assert_eq!(p.revision(), p.view().revision);
    p.dispatch(Action::Next).unwrap();
    assert_eq!(p.revision(), 2);
    assert_eq!(p.revision(), p.view().revision);
}
