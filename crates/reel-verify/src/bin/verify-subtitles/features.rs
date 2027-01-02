use crate::dialog::save_as;
use crate::session::{close, ffmpeg, record, Fixture, Session};
use anyhow::{ensure, Context, Result};
use reel_verify::{delay, expect_same, js, num, text, until, wait};
use serde_json::{json, Value};
use std::fs;
use std::path::{absolute, Path, PathBuf};

const TRACK_MENU: &str = r#"button[aria-label="Subtitles and audio"]"#;
const VIDEO_MENU: &str = r#"button[aria-label="Video adjustments"]"#;
const QUEUE_BUTTON: &str = r#"button[aria-label="Queue"]"#;
const QUEUE_VIEW: &str = "#queue-view-toggle";
const PLAYLIST_NAME: &str = r#"input[aria-label="Playlist name"]"#;

fn pass(results: &mut Vec<Value>, check: &str, detail: Value) {
    record(results, check, detail);
    println!("PASS: {check}");
}

fn offset(ui: &mut Session, label: &str, value: &str) -> Result<()> {
    let expression = format!(
        r#"document.querySelector('output[aria-label="{label}"]')?.textContent === {}"#,
        js(value)
    );
    wait(&format!("{label} reads {value}"), || ui.truth(&expression))
}

fn focused(ui: &mut Session, selector: &str) -> Result<bool> {
    ui.truth(&format!("document.activeElement.matches({})", js(selector)))
}

fn playlist(ui: &mut Session) -> Result<Vec<Value>> {
    let entries = ui.get("playlist")?;
    let entries = entries.as_array().context("playlist")?.clone();
    for entry in &entries {
        ensure!(
            entry["filename"].is_string() && entry["id"].is_number(),
            "{entry}"
        );
    }
    Ok(entries)
}

fn filenames(ui: &mut Session) -> Result<Vec<String>> {
    Ok(playlist(ui)?
        .iter()
        .map(|entry| entry["filename"].as_str().unwrap_or_default().to_owned())
        .collect())
}

fn geometry(ui: &mut Session) -> Result<[f64; 6]> {
    let rect = ui.get("osd-dimensions")?;
    let field = |name: &str| num(&rect[name]);
    Ok([
        field("w")?,
        field("h")?,
        field("ml")?,
        field("mr")?,
        field("mt")?,
        field("mb")?,
    ])
}

fn fits(ui: &mut Session) -> Result<Option<[f64; 6]>> {
    let rect = geometry(ui)?;
    Ok((rect[4] > 5.0 && rect[5] > 5.0).then_some(rect))
}

fn dimensions(rect: [f64; 6]) -> Value {
    let [w, h, ml, mr, mt, mb] = rect;
    json!({ "w": w, "h": h, "ml": ml, "mr": mr, "mt": mt, "mb": mb })
}

fn read_saved(path: &Path, label: &str) -> Result<String> {
    until(label, || {
        Ok(fs::read_to_string(path)
            .ok()
            .filter(|saved| !saved.is_empty()))
    })
}

fn paths(paths: &[&Path]) -> Vec<String> {
    paths.iter().map(|path| text(path)).collect()
}

fn open(ui: &mut Session, files: &[&Path], append: bool) -> Result<Value> {
    ui.invoke(json!({ "type": "open_paths", "paths": paths(files), "append": append }))
}

fn point(ui: &mut Session, expression: &str) -> Result<(f64, f64)> {
    let point = ui.evaluate(expression)?;
    Ok((num(&point[0])?, num(&point[1])?))
}

fn scrub_back_to_the_start(ui: &mut Session, results: &mut Vec<Value>) -> Result<()> {
    let along = |fraction: f64| {
        format!(
            r#"(() => {{ const r = document.querySelector('[role=slider][aria-label="Seek"]').getBoundingClientRect(); return [r.left + 2 + (r.width - 4) * {fraction}, r.top + r.height / 2]; }})()"#
        )
    };
    let value = r#"Number(document.querySelector('[role=slider][aria-label="Seek"]').value)"#;
    ui.mpv(json!(["set_property", "pause", true]))?;
    ui.mpv(json!(["seek", 0, "absolute+exact"]))?;
    wait("slider at the start", || {
        ui.truth(&format!("{value} === 0"))
    })?;
    let (start, middle) = (point(ui, &along(0.0))?, point(ui, &along(0.5))?);
    ui.pointer("mouseMoved", start, false)?;
    ui.pointer("mousePressed", start, true)?;
    ui.pointer("mouseMoved", middle, true)?;
    wait("drag previews the middle", || {
        ui.truth(&format!("{value} > 50"))
    })?;
    ui.pointer("mouseMoved", start, true)?;
    wait("drag returns to the start", || {
        ui.truth(&format!("{value} === 0"))
    })?;
    ui.pointer("mouseReleased", start, false)?;
    wait("returned scrub seeks to the start", || {
        Ok(num(&ui.get("time-pos")?)? < 0.5)
    })?;
    ui.mpv(json!(["set_property", "pause", false]))?;
    wait("slider follows playback after a returned scrub", || {
        let shown = num(&ui.evaluate(value)?)?;
        Ok(shown > 0.5 && (shown - num(&ui.get("time-pos")?)?).abs() < 1.0)
    })?;
    ui.click(VIDEO_MENU, None)?;
    ui.click("#menu button", Some("Intro timing…"))?;
    wait("Mark intro start is available", || {
        ui.truth(r##"[...document.querySelectorAll("#menu button")].some(e => e.textContent.trim() === "Mark intro start" && !e.disabled)"##)
    })?;
    ui.key("#menu button", "Escape", 27)?;
    ui.evaluate("document.activeElement?.blur()")?;
    ui.mouse(40.0, 120.0)?;
    wait("controls hide after a returned scrub", || {
        ui.truth(r##"document.querySelector("#app").dataset.chrome === "hidden""##)
    })?;
    ui.mouse(44.0, 120.0)?;
    wait("controls wake before the scrub", || {
        ui.truth(r##"(() => { const e = document.querySelector("#controls"); return document.querySelector("#app").dataset.chrome === "shown" && getComputedStyle(e).visibility === "visible" && e.contains(document.elementFromPoint(innerWidth / 2, document.querySelector('[role=slider][aria-label="Seek"]').getBoundingClientRect().top + 2)); })()"##)
    })?;
    let (from, to) = (point(ui, &along(0.2))?, point(ui, &along(0.6))?);
    ui.pointer("mousePressed", from, true)?;
    ui.pointer("mouseMoved", to, true)?;
    ui.pointer("mouseReleased", to, false)?;
    wait("ordinary scrub commits", || {
        let position = num(&ui.get("time-pos")?)?;
        Ok(position > 70.0 && (num(&ui.evaluate(value)?)? - position).abs() < 1.0)
    })?;
    pass(
        results,
        "A scrub that returns to its start releases the timeline, Mark intro start, and auto-hide",
        json!({}),
    );
    Ok(())
}

fn surface_presses(ui: &mut Session, results: &mut Vec<Value>) -> Result<()> {
    let surface = (40.0, 120.0);
    ui.mpv(json!(["set_property", "pause", true]))?;
    ui.mouse(surface.0, surface.1)?;
    ensure!(
        ui.truth("document.elementFromPoint(40, 120)?.id === 'surface'")?,
        "the press must land on the surface"
    );
    ui.click(r#"button[aria-label="Playback speed"]"#, None)?;
    wait("speed menu opens", || {
        ui.truth(r##"Boolean(document.querySelector("#menu"))"##)
    })?;
    ui.pointer("mousePressed", surface, true)?;
    ui.pointer("mouseReleased", surface, false)?;
    wait("surface press dismisses the menu", || {
        ui.truth(r##"!document.querySelector("#menu")"##)
    })?;
    delay(300);
    ensure!(
        ui.get("pause")? == true,
        "dismissing a menu must not resume playback"
    );
    ui.pointer("mousePressed", surface, true)?;
    ui.pointer("mouseReleased", surface, false)?;
    wait("surface click resumes playback", || {
        ui.is("pause", &json!(false))
    })?;
    ui.mpv(json!(["set_property", "pause", true]))?;

    ui.evaluate(
        r#"(() => {
    window.__reelDrags = 0;
    const type = Object.getPrototypeOf(window.__TAURI__.window.getCurrentWindow());
    window.__reelStartDragging = type.startDragging;
    type.startDragging = async () => { window.__reelDrags += 1; };
  })()"#,
    )?;
    let edge = point(
        ui,
        r##"(() => {
    const r = document.querySelector("#controls").getBoundingClientRect();
    const at = (x, y) => document.elementFromPoint(x, y);
    for (let x = Math.ceil(r.left); x < r.right; x += 4)
      for (let y = Math.floor(r.bottom); y > r.top - 10; y--)
        if (at(x, y)?.id === "surface" && at(x, y + 4)?.closest("#controls")) return [x, y];
  })()"##,
    )?;
    let over_controls = (edge.0, edge.1 + 4.0);
    ensure!(
        ui.truth(&format!(
            "document.elementFromPoint({}, {})?.id !== 'surface'",
            over_controls.0, over_controls.1
        ))?,
        "the release must land outside the surface"
    );
    ui.pointer("mousePressed", edge, true)?;
    ui.pointer("mouseMoved", over_controls, true)?;
    ui.pointer("mouseReleased", over_controls, false)?;
    ui.pointer("mouseMoved", surface, false)?;
    delay(200);
    expect_same(
        &ui.evaluate("window.__reelDrags")?,
        json!(0),
        "window drags without a held button",
    )?;
    ui.pointer("mousePressed", surface, true)?;
    ui.pointer("mouseMoved", (surface.0 + 20.0, surface.1), true)?;
    wait("held surface press drags the window", || {
        ui.truth("window.__reelDrags === 1")
    })?;
    ui.pointer("mouseReleased", (surface.0 + 20.0, surface.1), false)?;
    ui.evaluate("Object.getPrototypeOf(window.__TAURI__.window.getCurrentWindow()).startDragging = window.__reelStartDragging")?;
    pass(
        results,
        "Surface presses neither resume playback behind a menu nor drag the window after release",
        json!({}),
    );
    Ok(())
}

fn play_after_a_long_last_frame(
    f: &Fixture,
    ui: &mut Session,
    results: &mut Vec<Value>,
) -> Result<()> {
    let slideshow = f.profile.join("slideshow.mkv");
    ffmpeg(&[
        "-y",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x180:r=1:d=4",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        &text(&slideshow),
    ])?;
    open(ui, &[&slideshow], false)?;
    let slideshow = text(&slideshow);
    wait("slideshow reaches its end", || {
        Ok(ui.get("path")? == slideshow.as_str()
            && ui.get("eof-reached")? == true
            && ui.get("pause")? == true)
    })?;
    let left = num(&ui.get("duration")?)? - num(&ui.get("time-pos")?)?;
    ensure!(left > 0.25, "the last frame must start early: {left}");
    delay(300);
    ui.evaluate("document.activeElement?.blur()")?;
    ui.stroke(" ", 32, Some(" "))?;
    wait("Play starts over after a long last frame", || {
        Ok(ui.get("pause")? == false
            && ui.get("eof-reached")? == false
            && num(&ui.get("time-pos")?)? < 3.0)
    })?;
    pass(
        results,
        "Play starts over when the last frame begins well before the duration",
        json!({ "left": left }),
    );
    Ok(())
}

pub fn run(f: &Fixture, slot: &mut Option<Session>, results: &mut Vec<Value>) -> Result<()> {
    let media = f.media.as_path();
    let second = f.profile.join("second 媒体.mkv");
    let missing = f.profile.join("removed.mkv");
    fs::copy(media, &second)?;
    fs::copy(media, &missing)?;

    let ui = slot.insert(Session::launch(f, std::slice::from_ref(&f.media), media)?);
    ui.property("current-ao", json!("null"))?;
    pass(results, "Native UI checks use no speaker output", json!({}));
    ui.click(TRACK_MENU, None)?;
    ui.click(
        r#"button[aria-label="Decrease Audio delay by 100 ms"]"#,
        None,
    )?;
    offset(ui, "Audio delay", "-0.100s")?;
    ui.property("audio-delay", json!(-0.1))?;
    ui.click(
        r#"button[aria-label="Increase Audio delay by 100 ms"]"#,
        None,
    )?;
    ui.click(
        r#"button[aria-label="Increase Audio delay by 100 ms"]"#,
        None,
    )?;
    offset(ui, "Audio delay", "+0.100s")?;
    ui.click(r#"button[aria-label="Reset Audio delay"]"#, None)?;
    offset(ui, "Audio delay", "+0.000s")?;
    ui.property("audio-delay", json!(0))?;
    ui.key("#menu button", "z", 90)?;
    offset(ui, "Subtitle delay", "-0.100s")?;
    ui.key("#menu button", "x", 88)?;
    offset(ui, "Subtitle delay", "+0.000s")?;
    ui.click(
        r#"button[aria-label="Decrease Subtitle delay by 100 ms"]"#,
        None,
    )?;
    ui.property("sub-delay", json!(-0.1))?;
    ui.click(
        r#"button[aria-label="Increase Subtitle delay by 100 ms"]"#,
        None,
    )?;
    ui.click(
        r#"button[aria-label="Increase Subtitle delay by 100 ms"]"#,
        None,
    )?;
    offset(ui, "Subtitle delay", "+0.100s")?;
    ui.click(r#"button[aria-label="Reset Subtitle delay"]"#, None)?;
    ui.property("sub-delay", json!(0))?;
    ui.click(r#"#menu button[role="menuitemradio"]"#, Some("Off"))?;
    wait("subtitles off", || {
        Ok(ui
            .get("track-list")?
            .as_array()
            .context("track-list")?
            .iter()
            .all(|track| track["type"] != "sub" || track["selected"] != true))
    })?;
    ui.click(TRACK_MENU, None)?;
    ui.click(
        r#"#menu button[role="menuitemradio"]"#,
        Some("Embedded SRT"),
    )?;
    ui.property("sid", json!(1))?;
    pass(
        results,
        "Delay buttons, signed readouts, Z/X and subtitle track selection use live mpv state",
        json!({}),
    );

    ui.resize(440.0, 280.0)?;
    wait("minimum player size", || {
        ui.truth("innerWidth === 440 && innerHeight === 280")
    })?;
    ui.mpv(json!(["loadfile", text(&second), "append"]))?;
    ui.click(QUEUE_BUTTON, None)?;
    wait("compact queue entries", || {
        ui.truth(r##"document.querySelectorAll("#queue li").length === 2"##)
    })?;
    ensure!(focused(ui, QUEUE_VIEW)?, "queue view toggle has focus");
    ensure!(
        ui.truth(r##"(() => { const list = document.querySelector("#queue .queue-scroll"); list.scrollTop = list.scrollHeight; return list.scrollTop > 0; })()"##)?,
        "compact queue scrolls"
    );
    ui.key(QUEUE_VIEW, "Enter", 13)?;
    wait("Playlists opens", || {
        ui.truth(r##"document.querySelector("#queue h2")?.textContent === "Playlists""##)
    })?;
    ensure!(focused(ui, QUEUE_VIEW)?, "queue view toggle keeps focus");
    expect_same(
        &ui.evaluate(r##"document.querySelector("#queue .queue-scroll").scrollTop"##)?,
        json!(0),
        "Playlists scroll position",
    )?;
    ui.stroke("Tab", 9, None)?;
    ensure!(focused(ui, PLAYLIST_NAME)?, "Tab reaches the playlist name");
    ui.key(PLAYLIST_NAME, "Escape", 27)?;
    expect_same(
        &ui.evaluate(r##"document.querySelector("#queue h2")?.textContent"##)?,
        json!("Queue"),
        "queue heading",
    )?;
    ensure!(
        focused(ui, QUEUE_VIEW)?,
        "Escape restores focus to the view toggle"
    );
    ui.click(QUEUE_VIEW, None)?;
    ui.click(QUEUE_VIEW, None)?;
    ensure!(
        focused(ui, QUEUE_VIEW)?,
        "view toggle keeps focus after Back"
    );
    ui.key(QUEUE_VIEW, "Escape", 27)?;
    expect_same(
        &ui.evaluate(r##"document.querySelector("#queue")"##)?,
        Value::Null,
        "queue closed",
    )?;
    ensure!(
        focused(ui, QUEUE_BUTTON)?,
        "focus returns to the Queue button"
    );
    ui.mpv(json!(["playlist-remove", 1]))?;
    pass(
        results,
        "At 440 by 280, Playlists opens by keyboard, tabs to the name field, and restores focus on Back and Escape",
        json!({}),
    );

    let fit = until("embedded Fit letterboxing at 440 by 280", || fits(ui))?;
    ensure!(
        num(&ui.get("wid")?)? > 0.0,
        "mpv renders into an embedded window"
    );
    ui.click(VIDEO_MENU, None)?;
    ui.click("#menu button", Some("Fill"))?;
    ui.property("panscan", json!(1))?;
    let fill = until("embedded Fill crops the sides", || {
        let rect = geometry(ui)?;
        Ok((rect[4].abs() <= 1.0 && rect[2] < -10.0).then_some(rect))
    })?;
    ui.click("#menu button", Some("Fit"))?;
    until("embedded Fit restored", || fits(ui))?;
    for (label, ratio) in [
        ("1:1", 1.0),
        ("4:3", 4.0 / 3.0),
        ("16:9", 16.0 / 9.0),
        ("21:9", 21.0 / 9.0),
    ] {
        ui.click("#menu button", Some(label))?;
        wait(&format!("{label} rendered aspect ratio"), || {
            let [w, h, ml, mr, mt, mb] = geometry(ui)?;
            Ok(((w - ml - mr) / (h - mt - mb) - ratio).abs() < 0.025)
        })?;
        expect_same(
            &ui.evaluate(&format!(r#"[...document.querySelectorAll('#menu button')].find(e => e.textContent === "{label}").getAttribute('aria-checked')"#))?,
            json!("true"),
            label,
        )?;
    }
    ui.click("#menu button", Some("Original"))?;
    until("original aspect restored", || fits(ui))?;
    ui.click("#menu button", Some("Rotate 90°"))?;
    ui.property("video-rotate", json!(90))?;
    let rotated = until("embedded rotated geometry", || {
        let rect = geometry(ui)?;
        Ok((rect[2] > 100.0 && rect[3] > 100.0).then_some(rect))
    })?;
    ui.click(r#"button[aria-label="Reset rotation"]"#, None)?;
    ui.property("video-rotate", json!(0))?;
    until("embedded rotation reset", || fits(ui))?;
    ui.click("#cinema-toggle", None)?;
    ensure!(
        ui.truth(r##"document.querySelector("#menu") === null && document.querySelector('button[aria-label="Video adjustments"]').matches(":disabled")"##)?,
        "Cinema Mode closes and disables video adjustments"
    );
    ui.key("#cinema-toggle", "x", 88)?;
    ui.property("sub-delay", json!(0))?;
    ui.key("#cinema-toggle", "Escape", 27)?;
    ui.click(r#"button[aria-label="Full screen"]"#, None)?;
    wait("fullscreen enters", || {
        ui.truth(r##"document.querySelector("#app").dataset.fullscreen === "true""##)
    })?;
    ui.click(r#"button[aria-label="Exit full screen"]"#, None)?;
    wait("fullscreen exits", || {
        ui.truth(r##"document.querySelector("#app").dataset.fullscreen === "false""##)
    })?;
    ui.key(r#"[role=slider][aria-label="Seek"]"#, "Home", 36)?;
    wait("seek after video adjustments", || {
        Ok(num(&ui.get("time-pos")?)? < 4.0)
    })?;
    pass(
        results,
        "Fit, Fill, aspect, and rotation change embedded mpv geometry at minimum size with Cinema, fullscreen, and seek",
        json!({ "fit": dimensions(fit), "fill": dimensions(fill), "rotated": dimensions(rotated) }),
    );

    ui.resize(900.0, 520.0)?;
    wait("room for all queue rows", || ui.truth("innerWidth === 900"))?;
    open(ui, &[&missing, &second, media], true)?;
    ui.click(QUEUE_BUTTON, None)?;
    wait("queue entries in WebView2", || {
        ui.truth(r##"document.querySelectorAll("#queue li").length === 4"##)
    })?;
    let original = playlist(ui)?;
    let active = original.get(3).context("fourth queue entry")?["id"].clone();
    ui.evaluate(r##"document.querySelector("#queue li:last-child .queue-title").scrollIntoView({block:"nearest"})"##)?;
    ui.click("#queue li:last-child .queue-title", None)?;
    wait("select the second copy of the same path", || {
        Ok(playlist(ui)?
            .get(3)
            .is_some_and(|entry| entry["current"] == true))
    })?;
    ui.mpv(json!(["seek", 25, "absolute+exact"]))?;
    ui.mpv(json!(["set_property", "audio-delay", -0.225]))?;
    ui.mpv(json!(["set_property", "sub-delay", 0.35]))?;
    ui.click(r#"#queue li:last-child button[aria-label$=" up"]"#, None)?;
    wait("move active duplicate up", || {
        Ok(playlist(ui)?
            .get(2)
            .is_some_and(|entry| entry["id"] == active))
    })?;
    ui.key(
        r#"#queue li:nth-child(3) button[aria-label$=" down"]"#,
        "Enter",
        13,
    )?;
    wait("move active duplicate back to end", || {
        Ok(playlist(ui)?
            .get(3)
            .is_some_and(|entry| entry["id"] == active))
    })?;
    wait(
        "keyboard focus follows an item moved to the queue boundary",
        || {
            ui.truth(r##"document.activeElement === document.querySelector("#queue li:last-child .queue-title")"##)
        },
    )?;
    ui.click(r#"#queue li:nth-child(3) button[aria-label$=" up"]"#, None)?;
    let reordered = playlist(ui)?;
    let ids: Vec<Value> = reordered.iter().map(|entry| entry["id"].clone()).collect();
    expect_same(
        &Value::Array(ids),
        json!([
            original[0]["id"],
            original[2]["id"],
            original[1]["id"],
            active
        ]),
        "reordered queue",
    )?;
    ensure!(
        reordered[3]["current"] == true,
        "the active duplicate stays current"
    );
    ensure!(
        num(&ui.get("time-pos")?)? >= 25.0,
        "position survives the reorder"
    );
    ui.property("pause", json!(false))?;
    ui.click("#cinema-toggle", None)?;
    ensure!(
        ui.truth(r##"document.querySelector("#queue") === null"##)?,
        "Cinema Mode closes the queue"
    );
    ui.key("#cinema-toggle", "Escape", 27)?;
    close(slot);
    ensure!(
        fs::read_dir(f.native.join("mpv").join("watch_later"))?.count() > 0,
        "watch-later files saved"
    );
    let persisted_queue = f.native.join("queue.json");
    let before_offline = fs::read_to_string(&persisted_queue)?;
    fs::remove_file(&missing)?;
    let ui = slot.insert(Session::launch(f, &[], media)?);
    let restored = playlist(ui)?;
    expect_same(
        &json!(filenames(ui)?),
        json!(paths(&[media, &second, media])),
        "restored queue",
    )?;
    ensure!(
        restored[2]["current"] == true,
        "restored duplicate is current"
    );
    ensure!(num(&ui.get("time-pos")?)? >= 25.0, "restored position");
    ui.click(TRACK_MENU, None)?;
    wait("watch-later delays visible on restart", || {
        ui.truth(r#"document.querySelector('output[aria-label="Audio delay"]')?.textContent === "-0.225s" && document.querySelector('output[aria-label="Subtitle delay"]')?.textContent === "+0.350s""#)
    })?;
    ensure!(
        fs::read_to_string(&persisted_queue)? == before_offline,
        "opening a filtered queue must preserve its saved paths"
    );
    pass(
        results,
        "Reorder preserves the active duplicate, position, and keyboard focus; launch skips offline paths and shows resumed delays",
        json!({}),
    );

    ui.key("#menu button", "Escape", 27)?;
    ui.click(QUEUE_BUTTON, None)?;
    ui.click(r#"button[aria-label="Export queue"]"#, None)?;
    let current_export = f.profile.join("queue.m3u8");
    save_as(ui.app.id(), &current_export)?;
    let expected_m3u8 = "#EXTM3U\n./embedded-srt.mkv\n./second 媒体.mkv\n./embedded-srt.mkv\n";
    ensure!(
        read_saved(&current_export, "queue M3U8 saved by the dialog")? == expected_m3u8,
        "queue M3U8 contents"
    );
    ui.click("#queue header button", Some("Playlists"))?;
    ui.click(PLAYLIST_NAME, None)?;
    ui.cdp("Input.insertText", json!({ "text": "Night session" }))?;
    ui.click("#queue button", Some("Save queue"))?;
    wait("named playlist saved", || {
        ui.truth(r#"Boolean(document.querySelector('button[title="Open Night session"]'))"#)
    })?;
    close(slot);
    let ui = slot.insert(Session::launch(f, std::slice::from_ref(&second), &second)?);
    expect_same(
        &json!(filenames(ui)?),
        json!(paths(&[&second])),
        "explicit launch queue",
    )?;
    pass(
        results,
        "Explicit media launch takes precedence over the saved queue",
        json!({}),
    );
    ui.click(QUEUE_BUTTON, None)?;
    ui.click("#queue header button", Some("Playlists"))?;
    ui.click(r#"button[aria-label="Export Night session"]"#, None)?;
    let saved_export = f.profile.join("saved.m3u8");
    save_as(ui.app.id(), &saved_export)?;
    ensure!(
        read_saved(&saved_export, "named M3U8 saved by the dialog")? == expected_m3u8,
        "named M3U8 contents"
    );
    ui.click(r#"button[title="Open Night session"]"#, None)?;
    wait(
        "named playlist replaces the current queue and restores the active duplicate",
        || {
            let items = playlist(ui)?;
            Ok(items.len() == 3 && items[2]["current"] == true)
        },
    )?;
    expect_same(
        &json!(filenames(ui)?),
        json!(paths(&[media, &second, media])),
        "named playlist queue",
    )?;
    ui.click("#queue header button", Some("Playlists"))?;
    let playlists_path = f.native.join("playlists.json");
    let saved_playlists = fs::read_to_string(&playlists_path)?;
    ui.click(
        r#"button[aria-label="Remove playlist Night session"]"#,
        None,
    )?;
    wait("playlist removed", || {
        ui.truth(r#"!document.querySelector('button[title="Open Night session"]')"#)
    })?;
    expect_same(
        &serde_json::from_str(&fs::read_to_string(&playlists_path)?)?,
        json!({}),
        "playlists after removal",
    )?;
    ensure!(
        playlist(ui)?
            .get(2)
            .is_some_and(|entry| entry["current"] == true),
        "removing a playlist keeps the queue"
    );
    ui.mpv(json!(["loadlist", text(&saved_export), "replace"]))?;
    let reimported = filenames(ui)?
        .iter()
        .map(|name| absolute(name).map(|path| text(&path)))
        .collect::<std::io::Result<Vec<_>>>()?;
    expect_same(
        &json!(reimported),
        json!(paths(&[media, &second, media])),
        "reimported M3U8",
    )?;
    pass(
        results,
        "Named playlists survive restart, reopen and remove; both native exports preserve UTF-8, order and duplicates and mpv can reopen the M3U8",
        json!({}),
    );

    ui.click(QUEUE_VIEW, None)?;
    fs::write(&playlists_path, saved_playlists)?;
    ui.click(QUEUE_VIEW, None)?;
    wait(
        "reopened Playlists shows names saved on disk while Reel was open",
        || ui.truth(r#"Boolean(document.querySelector('button[title="Open Night session"]'))"#),
    )?;
    pass(
        results,
        "Opening Playlists refreshes names from disk",
        json!({}),
    );

    close(slot);
    let offline = f.profile.join("offline.mkv");
    let folder = f.profile.join("fallback");
    let child = folder.join("clip.mkv");
    fs::create_dir(&folder)?;
    fs::copy(media, &child)?;
    let saved_paths = json!({ "paths": paths(&[&offline, &folder]), "active": 0 }).to_string();
    fs::write(&persisted_queue, &saved_paths)?;
    let ui = slot.insert(Session::launch(f, &[], &child)?);
    let corrupt = f.profile.join("bad.mkv");
    fs::write(&corrupt, "not a video")?;
    open(ui, &[&corrupt], false)?;
    wait("corrupt replacement rejected", || {
        ui.truth(r##"document.querySelector("#osd").textContent.includes("This file cannot be played")"##)
    })?;
    close(slot);
    ensure!(
        fs::read_to_string(&persisted_queue)? == saved_paths,
        "folder expansion and a failed replacement must preserve the offline item"
    );
    fs::copy(media, &offline)?;
    *slot = Some(Session::launch(f, &[], &offline)?);
    pass(
        results,
        "Folder fallback and a corrupt replacement preserve the active file for the next launch",
        json!({}),
    );

    close(slot);
    fs::remove_file(&offline)?;
    let ui = slot.insert(Session::launch(f, &[], &child)?);
    let replacement_folder = f.profile.join("replacement");
    let replacement: PathBuf = replacement_folder.join("good.mkv");
    fs::create_dir(&replacement_folder)?;
    fs::copy(media, &replacement)?;
    open(ui, &[&replacement_folder], false)?;
    let replacement_text = text(&replacement);
    wait("valid replacement folder plays", || {
        Ok(ui.get("path")? == replacement_text.as_str())
    })?;
    wait("successful replacement saved", || {
        Ok(fs::read_to_string(&persisted_queue)?.contains("good.mkv"))
    })?;
    expect_same(
        &serde_json::from_str(&fs::read_to_string(&persisted_queue)?)?,
        json!({ "paths": [replacement_text], "active": 0 }),
        "saved replacement queue",
    )?;
    pass(
        results,
        "A confirmed replacement from an expanded folder can update the protected queue",
        json!({}),
    );
    scrub_back_to_the_start(ui, results)?;
    surface_presses(ui, results)?;
    play_after_a_long_last_frame(f, ui, results)
}
