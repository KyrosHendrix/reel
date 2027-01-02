use crate::session::{close, ffmpeg, record, Fixture, Session};
use anyhow::{ensure, Context, Result};
use reel_verify::{delay, expect_same, js, num, root, same, text, until, wait};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

const OUTLINE: &str = r#"[role=slider][aria-label="Outline thickness"]"#;
const TEXT_SIZE: &str = r#"[role=slider][aria-label="Text size"]"#;
const POSITION: &str = r#"[role=slider][aria-label="Vertical position"]"#;
const REMAINING: &str = r#"button[aria-label="Toggle remaining time"]"#;

fn default_font(s: &mut Session) -> Result<bool> {
    Ok(
        s.get("sub-font")? == "Arial"
            && s.get("sub-bold")? == true
            && s.get("sub-italic")? == false,
    )
}

fn soft_shadow(s: &mut Session) -> Result<bool> {
    Ok(s.get("sub-border-color")? == "#00000000"
        && num(&s.get("sub-shadow-offset")?)? > 0.0
        && num(&s.get("sub-blur")?)? > 0.0)
}

fn time(s: &mut Session) -> Result<f64> {
    num(&s.get("time-pos")?)
}

fn size(value: &Value) -> Result<(f64, f64)> {
    Ok((num(&value["width"])?, num(&value["height"])?))
}

fn pixels(output: &Path, name: &str) -> Result<Value> {
    let frame = ffmpeg(&[
        "-loglevel",
        "error",
        "-i",
        &text(&output.join(name)),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-",
    ])?;
    ensure!(frame.len() >= 3, "{name} decoded to no pixels");
    let (background_r, background_g, background_b) = (frame[0], frame[1], frame[2]);
    let (mut count, mut near_black, mut darkened, mut white) = (0, 0, 0, 0);
    let (mut top, mut bottom) = (720_i64, 0_i64);
    for (index, pixel) in frame.as_chunks::<3>().0.iter().enumerate() {
        let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
        if r.max(g).max(b) <= 5 {
            near_black += 1;
        }
        if r < background_r && g < background_g && b < background_b {
            darkened += 1;
        }
        if r.min(g).min(b) >= 245 {
            white += 1;
        }
        if r > 160
            && g > 140
            && (if name == "after.png" {
                b < 140
            } else {
                b > 140
            })
        {
            count += 1;
            let y = (index / 1280) as i64;
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    Ok(json!({
        "count": count, "top": top, "bottom": bottom, "height": bottom - top + 1,
        "nearBlack": near_black, "darkened": darkened, "white": white,
    }))
}

fn int(value: &Value, field: &str) -> Result<i64> {
    value[field]
        .as_i64()
        .with_context(|| format!("{field} in {value}"))
}

fn drop_at_queue(ui: &mut Session, media: &Path, below: bool) -> Result<Value> {
    ui.evaluate(&format!(
        r##"(() => {{
    const r = document.querySelector("#queue").getBoundingClientRect();
    const position = {{x: Math.round((r.left + 10) * devicePixelRatio),
      y: Math.round(({below} ? r.bottom + 6 : r.top + 10) * devicePixelRatio)}};
    return window.__TAURI__.event.emit("tauri://drag-drop", {{paths:[{}], position}});
  }})()"##,
        js(&text(media))
    ))
}

fn chrome(ui: &mut Session, state: &str) -> Result<bool> {
    ui.truth(&format!(
        r##"document.querySelector("#app").dataset.chrome === "{state}""##
    ))
}

fn fullscreen(ui: &mut Session, state: &str) -> Result<bool> {
    ui.truth(&format!(
        r##"document.querySelector("#app").dataset.fullscreen === "{state}""##
    ))
}

pub fn run(f: &Fixture, slot: &mut Option<Session>, results: &mut Vec<Value>) -> Result<()> {
    let s = slot.insert(Session::launch(
        f,
        std::slice::from_ref(&f.media),
        &f.media,
    )?);
    let tracks = s.get("track-list")?;
    ensure!(tracks
        .as_array()
        .context("track-list")?
        .iter()
        .any(|track| track["type"] == "sub"
            && track["codec"] == "subrip"
            && track["external"] != true));
    record(
        results,
        "native startup loads an embedded SRT track",
        json!({ "tracks": tracks }),
    );
    wait(
        "default Arial Bold renders embedded SRT with a soft shadow",
        || Ok(default_font(s)? && soft_shadow(s)? && s.is("sub-font-size", &json!(42))?),
    )?;
    s.appearance()?;
    expect_same(
        &s.evaluate(r##"document.querySelector("#subtitle-font-value")?.textContent"##)?,
        json!("Arial Bold"),
        "default font label",
    )?;
    record(
        results,
        "Arial Bold with a soft shadow is the default in Reel and mpv",
        json!({}),
    );
    for _ in 0..4 {
        s.key(OUTLINE, "ArrowRight", 39)?;
    }
    wait("hard outline for the comparison", || {
        Ok(s.is("sub-border-size", &json!(2))? && s.is("sub-shadow-offset", &json!(0))?)
    })?;
    s.mpv(json!([
        "screenshot-to-file",
        text(&f.output.join("hard-outline.png")),
        "subtitles"
    ]))?;
    s.key(OUTLINE, "Home", 36)?;
    wait("soft shadow restored for the comparison", || soft_shadow(s))?;
    s.mpv(json!([
        "screenshot-to-file",
        text(&f.output.join("before.png")),
        "subtitles"
    ]))?;
    s.screenshot("popover-open.png")?;
    s.click(
        r#"button[aria-labelledby="subtitle-font-label subtitle-font-value"]"#,
        None,
    )?;
    s.screenshot("font-open.png")?;
    expect_same(
        &s.evaluate(r##"Array.from(document.querySelectorAll("#font-menu button"), button => button.textContent)"##)?,
        json!(["Arial Bold", "Segoe UI Semibold", "Arial"]),
        "font choices",
    )?;
    s.click(r#"[role="menuitemradio"]"#, Some("Segoe UI Semibold"))?;
    s.key(TEXT_SIZE, "End", 35)?;
    s.key(OUTLINE, "End", 35)?;
    s.key(POSITION, "Home", 36)?;
    for _ in 0..7 {
        s.key(POSITION, "PageUp", 33)?;
    }
    s.click(r#"button[aria-label="Text color: Yellow"]"#, None)?;
    s.click(r#"button[aria-label="Outline color: Black"]"#, None)?;
    let expected = json!({
        "sub-font": "Segoe UI Semibold",
        "sub-bold": false,
        "sub-font-size": 72,
        "sub-shadow-offset": 0,
        "sub-blur": 0,
        "sub-color": "#FFE066",
        "sub-border-size": 6,
        "sub-border-color": "#000000",
        "sub-pos": 70,
    });
    let mut actual = Map::new();
    for (name, value) in expected.as_object().context("expected appearance")? {
        wait(&format!("UI reaches mpv: {name}"), || {
            let current = s.get(name)?;
            actual.insert(name.clone(), current.clone());
            Ok(
                match value.as_str().and_then(|value| value.strip_prefix('#')) {
                    Some(rgb) => {
                        let color = current.as_str().unwrap_or_default().to_uppercase();
                        let color = color.strip_prefix('#').unwrap_or(&color);
                        [rgb.to_owned(), format!("{rgb}FF"), format!("FF{rgb}")]
                            .iter()
                            .any(|candidate| candidate == color)
                    }
                    None => same(&current, value),
                },
            )
        })?;
    }
    record(
        results,
        "all appearance settings reach the native mpv process through UI interaction",
        json!({ "actual": actual }),
    );
    let internal = |action: Value| {
        format!(r#"window.__TAURI_INTERNALS__.invoke("player_action", {{ action: {action} }})"#)
    };
    s.evaluate(&internal(
        json!({ "type": "set_subtitle_margin", "value": 51 }),
    ))?;
    expect_same(&s.get("sub-margin-y")?, json!(51), "sub-margin-y")?;
    s.evaluate(&internal(json!({ "type": "set_volume", "value": 37 })))?;
    wait("semantic volume action reaches mpv", || {
        s.is("volume", &json!(37))
    })?;
    let view = s.evaluate(r#"window.__TAURI_INTERNALS__.invoke("player_snapshot")"#)?;
    num(&view["revision"])?;
    ensure!(view["preferences"]["remaining"].is_boolean(), "{view}");
    expect_same(&view["state"]["volume"], json!(37), "snapshot volume")?;
    expect_same(&view["preferences"]["volume"], json!(37), "saved volume")?;
    s.evaluate(&internal(json!({ "type": "toggle_remaining" })))?;
    ensure!(
        s.truth(r#"window.__TAURI_INTERNALS__.invoke("player_action", {action:{type:"set_speed",value:-1}}).then(() => false, () => true)"#)?,
        "Rust rejects invalid playback speed"
    );
    record(
        results,
        "semantic IPC updates native state and rejects invalid actions",
        json!({}),
    );
    let bounds = s.evaluate(r#"(() => { const p=document.querySelector("[data-slot=popover-content]"); const r=p.getBoundingClientRect(); return {width:r.width,height:r.height,scrollHeight:p.scrollHeight,clientHeight:p.clientHeight,overlay:!!document.querySelector("[data-slot=dialog-overlay]")}; })()"#)?;
    expect_same(&bounds["width"], json!(300), "popover width")?;
    ensure!(
        num(&bounds["height"])? < 360.0
            && num(&bounds["scrollHeight"])? <= num(&bounds["clientHeight"])?
            && bounds["overlay"] == false,
        "{bounds}"
    );
    record(
        results,
        "appearance uses a compact 300px popover without scrolling or a modal overlay",
        json!({ "bounds": bounds }),
    );
    delay(300);
    s.screenshot("appearance-dialog.png")?;
    s.mpv(json!([
        "screenshot-to-file",
        text(&f.output.join("after.png")),
        "subtitles"
    ]))?;
    let preferences = f.native.join("preferences.json");
    let saved = until("appearance saved by the Rust player", || {
        let saved: Value = serde_json::from_str(&fs::read_to_string(&preferences)?)?;
        let appearance = &saved["subtitleAppearance"];
        ensure!(appearance.is_object(), "{saved}");
        Ok(same(&appearance["size"], &json!(72)).then(|| appearance.clone()))
    })?;
    close(slot);

    let ui = slot.insert(Session::launch(
        f,
        std::slice::from_ref(&f.media),
        &f.media,
    )?);
    wait("saved font and size restored after process restart", || {
        Ok(ui.get("sub-font")? == "Segoe UI Semibold" && ui.is("sub-font-size", &json!(72))?)
    })?;
    wait("saved position restored after process restart", || {
        ui.is("sub-pos", &json!(70))
    })?;
    let reread: Value = serde_json::from_str(&fs::read_to_string(&preferences)?)?;
    expect_same(
        &reread["subtitleAppearance"],
        saved.clone(),
        "saved appearance",
    )?;
    record(
        results,
        "saved appearance survives a real application restart",
        json!({ "saved": saved }),
    );
    ui.appearance()?;
    ui.click(r#"button[aria-label="Reset to defaults"]"#, None)?;
    wait("reset reaches mpv", || {
        Ok(default_font(ui)?
            && soft_shadow(ui)?
            && ui.is("sub-font-size", &json!(42))?
            && ui.is("sub-pos", &json!(100))?)
    })?;
    record(results, "reset restores native defaults", json!({}));
    ui.screenshot("appearance-compact.png")?;
    let (width, height) = size(&ui.evaluate("({width: innerWidth, height: innerHeight})")?)?;
    ui.resize(800.0, 441.0)?;
    wait("short window for subtitle appearance", || {
        ui.truth("Math.abs(innerHeight - 441) <= 1")
    })?;
    ensure!(
        ui.truth(
            r##"(() => {
    const panel = document.querySelector("#appearance");
    panel.scrollTop = panel.scrollHeight;
    const footer = panel.querySelector("footer").getBoundingClientRect();
    const scrollsToFooter = panel.scrollTop > 0 && footer.bottom <= panel.getBoundingClientRect().bottom;
    panel.scrollTop = 0;
    return scrollsToFooter;
  })()"##
        )?,
        "Subtitle Appearance must scroll to its footer inside a short window"
    );
    ui.resize(width, height)?;
    wait("restore window height", || {
        ui.truth(&format!("Math.abs(innerHeight - {height}) <= 1"))
    })?;
    record(
        results,
        "subtitle appearance scrolls within a short window",
        json!({}),
    );
    ui.click(r#"button[aria-label="Close subtitle appearance"]"#, None)?;
    wait("focus restored to subtitles button", || {
        ui.truth(r#"document.activeElement?.getAttribute("aria-label") === "Subtitles and audio""#)
    })?;
    record(
        results,
        "closing the popover restores keyboard focus",
        json!({}),
    );
    ui.resize(1600.0, 660.0)?;
    wait("wide player window", || {
        ui.truth("Math.abs(innerWidth - 1600) <= 1")
    })?;
    let controls = ui.evaluate(
        r##"(() => {
      const dock = document.querySelector("#controls").getBoundingClientRect();
      const timeline = document.querySelector("#seek-area").getBoundingClientRect();
      const play = document.querySelector(".transport-controls .play").getBoundingClientRect();
      const title = document.querySelector("#playback-title").getBoundingClientRect();
      return {
        width: dock.width,
        height: dock.height,
        viewport: innerWidth,
        timeline: timeline.width,
        centerOffset: play.left + play.width / 2 - innerWidth / 2,
        timelineAboveTransport: timeline.bottom < play.top,
        titleAboveTimeline: title.bottom <= timeline.top && Math.abs(title.left - timeline.left) <= 1,
        topBarText: document.querySelector("#topbar").textContent.trim(),
        topEdgeDraggable: document.elementFromPoint(20, 16).hasAttribute("data-tauri-drag-region"),
      };
    })()"##,
    )?;
    let (dock_width, dock_height) = size(&controls)?;
    ensure!(
        dock_width >= num(&controls["viewport"])? * 0.9,
        "{controls}"
    );
    ensure!(dock_height <= 132.0, "{controls}");
    ensure!(
        (num(&controls["timeline"])? - dock_width).abs() <= 1.0,
        "{controls}"
    );
    ensure!(
        num(&controls["centerOffset"])?.abs() <= 1.0 && controls["timelineAboveTransport"] == true,
        "{controls}"
    );
    ensure!(
        controls["titleAboveTimeline"] == true && controls["topEdgeDraggable"] == true,
        "{controls}"
    );
    expect_same(&controls["topBarText"], json!(""), "top bar text")?;
    record(
        results,
        "video title sits above the wide timeline and the top edge remains draggable",
        json!({ "controls": controls }),
    );
    ui.resize(width, height)?;
    wait("restore window width", || {
        ui.truth(&format!("Math.abs(innerWidth - {width}) <= 1"))
    })?;
    ui.screenshot("controls-compact.png")?;
    ui.invoke(json!({ "type": "open_paths", "paths": [text(&f.srt)], "append": false }))?;
    wait("external SRT selected", || {
        Ok(ui
            .get("track-list")?
            .as_array()
            .context("track-list")?
            .iter()
            .any(|track| {
                track["type"] == "sub" && track["external"] == true && track["selected"] == true
            }))
    })?;
    wait("external SRT renders", || {
        Ok(ui
            .get("sub-text")?
            .as_str()
            .is_some_and(|text| text.contains("Reel subtitle appearance")))
    })?;
    ensure!(default_font(ui)?, "external SRT uses the default font");
    ensure!(soft_shadow(ui)?, "external SRT uses the soft shadow");
    record(
        results,
        "standalone SRT loads and renders with Arial Bold and a soft shadow",
        json!({}),
    );
    let before = pixels(&f.output, "before.png")?;
    let hard_outline = pixels(&f.output, "hard-outline.png")?;
    let after = pixels(&f.output, "after.png")?;
    ensure!(
        int(&hard_outline, "nearBlack")? > 100 && int(&before, "nearBlack")? == 0,
        "the default shadow removes the nearly black stroke"
    );
    ensure!(
        int(&before, "darkened")? > 100,
        "the shadow still darkens pixels around the text"
    );
    ensure!(
        int(&before, "white")? as f64 >= int(&hard_outline, "white")? as f64 * 0.95,
        "the white glyphs stay sharp"
    );
    record(
        results,
        "the same frame shows a shadow without a hard stroke or blurred white glyphs",
        json!({ "hardOutline": hard_outline, "softShadow": before }),
    );
    ensure!(
        int(&before, "count")? > 100 && int(&after, "count")? > 100,
        "screenshots contain white baseline and yellow customized glyphs"
    );
    ensure!(
        int(&after, "height")? > int(&before, "height")?,
        "customized text is larger"
    );
    ensure!(
        int(&after, "top")? < int(&before, "top")?,
        "customized text moved higher"
    );
    record(
        results,
        "rendered subtitle pixels change color, grow larger, and move higher",
        json!({ "before": before, "after": after }),
    );

    ui.mpv(json!(["set_property", "pause", true]))?;
    let (width, height) = size(&ui.evaluate("({width: innerWidth, height: innerHeight})")?)?;
    let previous_margin = num(&ui.get("sub-margin-y")?)?;
    ui.resize(900.0, 410.0)?;
    wait(
        "paused resize increases subtitle clearance above the controls",
        || {
            if !ui.truth("Math.abs(innerHeight - 410) <= 1")? {
                return Ok(false);
            }
            let margin = num(&ui.get("sub-margin-y")?)?;
            let controls = num(&ui.evaluate(
                r##"document.querySelector("#controls").getBoundingClientRect().height"##,
            )?)?;
            Ok(margin > previous_margin && margin / 720.0 * 410.0 >= controls)
        },
    )?;
    record(
        results,
        "paused resize updates native subtitle clearance",
        json!({}),
    );
    ui.resize(width, height)?;
    ui.key("body", "q", 81)?;
    wait("queue shortcut", || {
        ui.truth(r##"Boolean(document.querySelector("#queue"))"##)
    })?;
    let seek = ui.evaluate(
        r##"(() => {
    const seek = document.querySelector("#seek-area").getBoundingClientRect();
    return {x: seek.left + seek.width * 0.9, y: seek.top + seek.height / 2};
  })()"##,
    )?;
    ui.mouse(num(&seek["x"])?, num(&seek["y"])?)?;
    wait("seek tooltip with queue open", || {
        ui.truth(r#"Boolean(document.querySelector(".seek-tooltip"))"#)
    })?;
    ensure!(
        ui.truth(
            r##"(() => {
    const tooltip = document.querySelector(".seek-tooltip");
    const rect = tooltip.getBoundingClientRect();
    const queue = document.querySelector("#queue").getBoundingClientRect();
    const x = rect.left + rect.width / 2;
    const y = rect.top + 4;
    tooltip.style.pointerEvents = "auto";
    const hit = tooltip.contains(document.elementFromPoint(x, y));
    tooltip.style.removeProperty("pointer-events");
    return hit && x > queue.left && x < queue.right && y > queue.top && y < queue.bottom;
  })()"##
        )?,
        "The seek tooltip must paint above the queue where they overlap"
    );
    record(
        results,
        "seek tooltip stays visible with the queue open",
        json!({}),
    );
    let queue_media = f.output.join("queue-second.mkv");
    fs::copy(&f.media, &queue_media)?;
    let queue_media_text = text(&queue_media);
    ui.invoke(json!({ "type": "open_paths", "paths": [queue_media_text], "append": true }))?;
    wait("native queue rendered", || {
        ui.truth(r##"document.querySelectorAll("#queue li").length === 2"##)
    })?;
    ui.click("#queue .queue-title", Some("queue-second"))?;
    wait("queue selection", || {
        Ok(ui.get("path")? == queue_media_text.as_str())
    })?;
    ui.click(
        r#"button[aria-label="Remove embedded-srt from queue"]"#,
        None,
    )?;
    wait("queue removal", || {
        ui.truth(r##"document.querySelectorAll("#queue li").length === 1"##)
    })?;
    ui.click("#queue .secondary", Some("Repeat off"))?;
    wait("queue repeat all", || Ok(ui.get("loop-playlist")? == "inf"))?;
    ui.click("#queue .secondary", Some("Repeat all"))?;
    wait("queue repeat one", || Ok(ui.get("loop-file")? == "inf"))?;
    record(
        results,
        "queue renders, selects, removes, and cycles repeat through the UI",
        json!({}),
    );

    ui.mpv(json!(["set_property", "pause", true]))?;
    ui.mpv(json!(["seek", 6, "absolute+exact"]))?;
    ui.key("body", "j", 74)?;
    wait("seek shortcut", || Ok(time(ui)? < 1.0))?;
    ui.key("body", "9", 57)?;
    wait("fraction shortcut, allowing keyframe snapping", || {
        Ok(time(ui)? >= 9.5)
    })?;
    ui.key("body", "m", 77)?;
    wait("mute shortcut", || Ok(ui.get("mute")? == true))?;
    ui.key("body", "m", 77)?;
    wait("unmute shortcut", || Ok(ui.get("mute")? == false))?;
    ui.mpv(json!(["set_property", "volume", 50]))?;
    wait(
        "volume observation reaches the slider before keyboard input",
        || {
            ui.truth(
                r#"document.querySelector('[role=slider][aria-label="Volume"]').value === "50""#,
            )
        },
    )?;
    ui.key(r#"[role=slider][aria-label="Volume"]"#, "ArrowLeft", 37)?;
    wait("native slider keyboard change", || {
        ui.is("volume", &json!(49))
    })?;
    ensure!(time(ui)? >= 9.5, "volume arrows must not trigger seeking");
    ui.key(r#"[role=slider][aria-label="Seek"]"#, "Home", 36)?;
    wait("seek slider commit", || Ok(time(ui)? < 1.0))?;
    let starts_negative = format!(
        r#"document.querySelector({}).textContent.startsWith("-")"#,
        js(REMAINING)
    );
    let was_remaining = ui.evaluate(&starts_negative)?;
    ui.click(REMAINING, None)?;
    wait("remaining-time display", || {
        Ok(ui.evaluate(&starts_negative)? != was_remaining)
    })?;
    record(
        results,
        "shortcuts and accessible sliders update native playback without key leakage",
        json!({}),
    );

    ui.click(r#"button[aria-label="Playback speed"]"#, None)?;
    ui.key("#menu button", "End", 35)?;
    ui.key("#menu button:last-child", "Enter", 13)?;
    wait("keyboard menu selection", || ui.is("speed", &json!(2)))?;
    ui.key("body", "?", 191)?;
    wait("help dialog", || {
        ui.truth(r##"Boolean(document.querySelector("#help[open]"))"##)
    })?;
    let before_help = ui.get("time-pos")?;
    ui.key("#help button", "j", 74)?;
    expect_same(
        &ui.get("time-pos")?,
        before_help,
        "help must suppress playback shortcuts",
    )?;
    ui.key("#help button", "Escape", 27)?;
    wait("help escape", || {
        ui.truth(r##"!document.querySelector("#help[open]")"##)
    })?;
    record(
        results,
        "menus support arrow navigation and help contains keyboard input",
        json!({}),
    );

    ui.appearance()?;
    ui.evaluate(
        r#"window.__reelOriginalInvoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async (...args) => {
      const result = await window.__reelOriginalInvoke(...args);
      if (args[0] === "player_action" && args[1]?.action?.type === "set_subtitle_appearance")
        await new Promise(resolve => setTimeout(resolve, 300));
      return result;
    };"#,
    )?;
    let rapid = (|| -> Result<()> {
        ui.key(TEXT_SIZE, "End", 35)?;
        ui.key(OUTLINE, "End", 35)?;
        expect_same(
            &ui.evaluate(r##"[...document.querySelectorAll("#appearance input")].slice(0,2).map(e=>Number(e.value))"##)?,
            json!([72, 6]),
            "draft slider values",
        )?;
        wait("rapid draft changes applied", || {
            Ok(ui.is("sub-font-size", &json!(72))? && ui.is("sub-border-size", &json!(6))?)
        })
    })();
    ui.evaluate("window.__TAURI__.core.invoke = window.__reelOriginalInvoke; delete window.__reelOriginalInvoke;")?;
    rapid?;
    ui.click(r#"button[aria-label="Close subtitle appearance"]"#, None)?;
    record(
        results,
        "rapid subtitle edits retain the latest draft while native replies are delayed",
        json!({}),
    );

    let title = r##"document.querySelector("#playback-title").textContent"##;
    let newest_title = ui.evaluate(title)?;
    ui.evaluate(
        r#"(async () => {
    const current = await window.__TAURI__.core.invoke("player_snapshot");
    const stale = structuredClone(current); stale.revision = 0; stale.state["media-title"] = "stale title";
    await window.__TAURI__.event.emit("player-state", stale);
    await window.__TAURI__.event.emit("player-state", {invalid:true});
  })()"#,
    )?;
    delay(150);
    expect_same(&ui.evaluate(title)?, newest_title, "playback title")?;
    ui.evaluate(r#"window.__TAURI__.event.emit("player-notice", "Native verification notice")"#)?;
    wait("native notice", || {
        ui.truth(r##"document.querySelector("#osd").textContent === "Native verification notice""##)
    })?;
    record(
        results,
        "stale and malformed snapshots cannot replace current state and native notices render",
        json!({}),
    );

    ui.evaluate(r#"window.__TAURI__.event.emit("tauri://drag-enter", {})"#)?;
    wait("native drag indicator", || {
        ui.truth(r##"Boolean(document.querySelector("#drop"))"##)
    })?;
    drop_at_queue(ui, &f.media, false)?;
    wait("drop onto queue appends", || {
        ui.truth(r##"document.querySelectorAll("#queue li").length === 2"##)
    })?;
    ui.evaluate(r#"window.__TAURI__.event.emit("tauri://drag-drop", {invalid:true})"#)?;
    delay(150);
    expect_same(
        &ui.evaluate(r##"document.querySelectorAll("#queue li").length"##)?,
        json!(2),
        "queue length after a malformed drop",
    )?;
    drop_at_queue(ui, &f.media, true)?;
    wait("drop below queue replaces", || {
        ui.is("playlist-count", &json!(1))
    })?;
    record(
        results,
        "Inside drops append, outside drops replace, and malformed drops are ignored",
        json!({}),
    );

    let is_fullscreen = "window.__TAURI__.window.getCurrentWindow().isFullscreen()";
    let on_top = "window.__TAURI__.window.getCurrentWindow().isAlwaysOnTop()";
    ui.key("body", "f", 70)?;
    wait("fullscreen entry", || fullscreen(ui, "true"))?;
    ensure!(ui.truth(is_fullscreen)?, "window is fullscreen");
    ui.click("#cinema-toggle", None)?;
    wait("cinema mode in fullscreen", || {
        ui.truth(r##"document.querySelector("#cinema-toggle").ariaPressed === "true""##)
    })?;
    ui.key("#cinema-toggle", "Escape", 27)?;
    wait("Escape unlocks cinema mode", || {
        ui.truth(r##"document.querySelector("#cinema-toggle").ariaPressed === "false""##)
    })?;
    ensure!(ui.truth(is_fullscreen)?, "window stays fullscreen");
    ui.key("body", "Escape", 27)?;
    wait("fullscreen exit", || fullscreen(ui, "false"))?;
    ui.key("body", "t", 84)?;
    wait("pin entry", || ui.truth(on_top))?;
    ui.key("body", "t", 84)?;
    wait("pin exit", || Ok(!ui.truth(on_top)?))?;
    record(
        results,
        "fullscreen and pin shortcuts change the actual native window",
        json!({}),
    );

    ui.resize(440.0, 280.0)?;
    delay(250);
    let small = ui.evaluate(
        r##"(() => {
    const controls = document.querySelector("#controls").getBoundingClientRect();
    const transport = document.querySelector(".transport-controls").getBoundingClientRect();
    const viewing = document.querySelector(".right-controls").getBoundingClientRect();
    return {width:innerWidth,height:innerHeight,controls:controls.toJSON(),
      viewingClearsTransport: viewing.left >= transport.right,
      buttons:[...document.querySelectorAll("#controls button")].filter(e=>getComputedStyle(e).display !== "none").map(e=>e.getBoundingClientRect().toJSON())};
  })()"##,
    )?;
    let (small_width, small_height) = size(&small)?;
    let dock = &small["controls"];
    ensure!(
        num(&dock["left"])? >= 0.0
            && num(&dock["right"])? <= small_width
            && num(&dock["bottom"])? <= small_height,
        "{small}"
    );
    for button in small["buttons"].as_array().context("buttons")? {
        ensure!(
            num(&button["left"])? >= 0.0 && num(&button["right"])? <= small_width,
            "{small}"
        );
    }
    ensure!(small["viewingClearsTransport"] == true, "{small}");
    ui.screenshot("controls-small.png")?;
    wait("transient notice clears", || {
        ui.truth(r##"document.querySelector("#osd").textContent === """##)
    })?;
    ui.mouse(100.0, 200.0)?;
    let cinema = ui.evaluate(&fs::read_to_string(root().join("scripts/check-cinema.js"))?)?;
    ensure!(
        cinema["passed"].as_u64().is_some_and(|passed| passed > 0)
            && same(&cinema["failed"], &json!(0)),
        "{cinema}"
    );
    record(
        results,
        "Cinema mode is beside Full screen and stays reachable while locked",
        cinema,
    );
    let progress_opacity =
        r##"getComputedStyle(document.querySelector("#cinema-progress")).opacity"##;
    ui.click("#cinema-toggle", None)?;
    let lock = ui.evaluate(r##"(() => { const r = document.querySelector("#cinema-toggle").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()"##)?;
    ui.mouse(100.0, 200.0)?;
    wait("cinema progress hidden away from the lock", || {
        ui.truth(&format!("{progress_opacity} === \"0\""))
    })?;
    ui.mouse(num(&lock["x"])?, num(&lock["y"])?)?;
    wait("cinema progress shows while the lock is hovered", || {
        ui.truth(&format!("{progress_opacity} === \"1\""))
    })?;
    let shown = ui.evaluate(r##"(() => { const p = document.querySelector("#cinema-progress"); const r = p.getBoundingClientRect(); const t = document.querySelector("#cinema-toggle").getBoundingClientRect(); return { text: p.textContent, left: r.left, right: r.right, lockLeft: t.left, clickThrough: getComputedStyle(p).pointerEvents }; })()"##)?;
    ensure!(
        num(&shown["right"])? <= num(&shown["lockLeft"])?
            && num(&shown["left"])? >= 0.0
            && shown["clickThrough"] == "none"
            && shown["text"]
                .as_str()
                .is_some_and(|text| text.contains(":") && text.contains('-')),
        "{shown}"
    );
    ui.screenshot("cinema-progress.png")?;
    ui.mouse(100.0, 200.0)?;
    wait(
        "cinema progress hides when the pointer leaves the lock",
        || ui.truth(&format!("{progress_opacity} === \"0\"")),
    )?;
    ui.key("#cinema-toggle", "Escape", 27)?;
    wait("Escape removes the cinema progress", || {
        ui.truth(r##"!document.querySelector("#cinema-progress")"##)
    })?;
    record(
        results,
        "Cinema progress shows only while the unlock button is hovered",
        shown,
    );
    ui.resize(1120.0, 660.0)?;
    ui.evaluate("document.activeElement?.blur()")?;
    ui.mouse(100.0, 200.0)?;
    ui.mpv(json!(["set_property", "pause", false]))?;
    wait("playback chrome auto-hide and title visibility", || {
        ui.truth(
            r##"(() => {
    const title = document.querySelector("#playback-title");
    return document.querySelector("#app").dataset.chrome === "hidden"
      && title !== null && getComputedStyle(title).visibility === "hidden";
  })()"##,
        )
    })?;
    ui.mouse(120.0, 220.0)?;
    wait("pointer wakes chrome", || chrome(ui, "shown"))?;
    record(
        results,
        "controls fit the minimum window and auto-hide wakes on pointer movement",
        json!({}),
    );

    expect_same(
        &ui.evaluate(r##"getComputedStyle(document.querySelector("#center-play")).visibility"##)?,
        json!("visible"),
        "center play visibility",
    )?;
    ui.click(r##"#center-play button[aria-label="Pause"]"##, None)?;
    wait("pause reveals center play button", || {
        ui.truth(r##"Boolean(document.querySelector("#center-play button[aria-label=Play]"))"##)
    })?;
    ui.click("#center-play button", None)?;
    wait("center play button resumes playback", || {
        Ok(ui.get("pause")? == false)
    })?;
    ui.mouse(120.0, 220.0)?;
    for paused in [true, false, true, false] {
        ui.stroke(" ", 32, Some(" "))?;
        let verb = if paused { "pauses" } else { "resumes" };
        wait(
            &format!("Space {verb} after mouse-resuming at center"),
            || Ok(ui.get("pause")? == paused),
        )?;
    }
    ui.click(REMAINING, None)?;
    let shown_remaining = ui.evaluate(&starts_negative)?;
    for paused in [true, false] {
        ui.stroke(" ", 32, Some(" "))?;
        let verb = if paused { "pauses" } else { "resumes" };
        wait(
            &format!("Space {verb} while a clicked button keeps focus"),
            || Ok(ui.get("pause")? == paused),
        )?;
    }
    expect_same(
        &ui.evaluate(&starts_negative)?,
        shown_remaining,
        "Space must not press a button focused by a click",
    )?;
    ui.click(REMAINING, None)?;
    ui.mouse(120.0, 220.0)?;
    wait(
        "controls auto-hide while a clicked button keeps focus",
        || chrome(ui, "hidden"),
    )?;
    ui.evaluate("document.activeElement?.blur()")?;
    ui.mouse(140.0, 220.0)?;
    ui.stroke("m", 77, Some("m"))?;
    wait("mute shortcut works after center resume", || {
        Ok(ui.get("mute")? == true)
    })?;
    ui.stroke("m", 77, Some("m"))?;
    wait("controls auto-hide after resuming at the center", || {
        chrome(ui, "hidden")
    })?;
    ui.mouse(140.0, 220.0)?;
    wait("wake before hidden queue drop", || chrome(ui, "shown"))?;
    ui.click(r#"button[aria-label="Queue"]"#, None)?;
    wait("open queue for hidden drop check", || {
        ui.truth(r##"Boolean(document.querySelector("#queue"))"##)
    })?;
    ui.evaluate("document.activeElement?.blur()")?;
    ui.mouse(120.0, 220.0)?;
    wait("hide chrome with queue open", || chrome(ui, "hidden"))?;
    drop_at_queue(ui, &f.media, false)?;
    delay(300);
    expect_same(
        &ui.get("playlist-count")?,
        json!(1),
        "drop over hidden queue replaces instead of appending",
    )?;
    ui.mouse(140.0, 220.0)?;
    wait("wake after hidden queue drop", || chrome(ui, "shown"))?;
    ui.click(r#"button[aria-label="Queue"]"#, None)?;
    wait("close queue after hidden drop check", || {
        ui.truth(r##"!document.querySelector("#queue")"##)
    })?;
    let chapter_meta = f.output.join("chapters.ffmeta");
    let chaptered = f.output.join("chaptered.mkv");
    fs::write(
        &chapter_meta,
        ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=4000\ntitle=Intro\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=4000\nEND=8000\ntitle=Episode\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=8000\nEND=12000\ntitle=End Credits\n",
    )?;
    ffmpeg(&[
        "-y",
        "-loglevel",
        "error",
        "-i",
        &text(&f.media),
        "-i",
        &text(&chapter_meta),
        "-map_metadata",
        "1",
        "-codec",
        "copy",
        &text(&chaptered),
    ])?;
    let chaptered_text = text(&chaptered);
    ui.invoke(json!({ "type": "open_paths", "paths": [chaptered_text, queue_media_text], "append": false }))?;
    wait("chaptered media loaded", || {
        Ok(ui.get("path")? == chaptered_text.as_str()
            && num(&ui.get("duration")?)? > 0.0
            && ui.get("seekable")? == true
            && ui.get("time-pos")?.is_number())
    })?;
    ui.mpv(json!(["set_property", "pause", true]))?;
    ui.mpv(json!(["seek", 1, "absolute+exact"]))?;
    wait("skip intro button appears", || {
        ui.truth(
            r##"document.querySelector("#skip-segment")?.textContent?.trim() === "Skip intro""##,
        )
    })?;
    ui.click("#skip-segment", None)?;
    wait("skip intro seeks to next chapter", || {
        Ok(time(ui)? >= 4.0 && ui.truth(r##"!document.querySelector("#skip-segment")"##)?)
    })?;
    ui.mpv(json!(["seek", 9, "absolute+exact"]))?;
    wait("next episode button appears in end credits", || {
        ui.truth(
            r##"document.querySelector("#skip-segment")?.textContent?.trim() === "Next episode""##,
        )
    })?;
    ui.click("#skip-segment", None)?;
    wait("next episode advances queue", || {
        Ok(ui.get("path")? == queue_media_text.as_str())
    })?;
    record(
        results,
        "chapter skip button skips intros and advances to the next episode in end credits",
        json!({}),
    );
    record(
        results,
        "center pause and resume allow controls to auto-hide after pointer exit",
        json!({}),
    );

    ui.mpv(json!(["set_property", "pause", true]))?;
    ui.evaluate(
        r#"(async () => {
    const view = await window.__TAURI__.core.invoke("player_snapshot");
    view.revision += 100;
    view.state["track-list"].push(
      {id:91,type:"sub",lang:"th"},
      {id:92,type:"sub",lang:"not_a_language"},
      {id:93,type:"sub",title:"<img src=x onerror=alert(1)>"},
    );
    await window.__TAURI__.event.emit("player-state", view);
  })()"#,
    )?;
    ui.click(r#"button[aria-label="Subtitles and audio"]"#, None)?;
    wait("localized track name", || {
        ui.truth(r##"document.querySelector("#menu").textContent.includes("Thai")"##)
    })?;
    ensure!(
        ui.truth(r##"document.querySelector("#menu").textContent.includes("not_a_language")"##)?,
        "invalid language codes are shown as written"
    );
    ensure!(
        ui.truth(r##"document.querySelector("#menu img") === null && document.querySelector("#menu").textContent.includes("<img src=x onerror=alert(1)>")"##)?,
        "track titles are escaped"
    );
    record(
        results,
        "track labels use platform language names, handle invalid codes, and escape markup",
        json!({}),
    );
    ensure!(
        ui.truth(
            r##"(async () => {
    const view = await window.__TAURI__.core.invoke("player_snapshot");
    view.revision += 101;
    view.state.seeking = true;
    view.state.pause = false;
    view.state["media-title"] = "Dexter.Resurrection.S02E02.Fallen.1080p.WEBRip.10Bit.DDP5.1.x265-NeoNoir.mkv";
    await window.__TAURI__.event.emit("player-state", view);
    await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
    return Boolean(document.querySelector("#spinner")) &&
      !document.querySelector("#center-play") &&
      document.querySelector("#playback-title")?.textContent === "Dexter Resurrection · S02E02 · Fallen" &&
      document.title === "Dexter Resurrection · S02E02 · Fallen - Reel";
  })()"##
        )?,
        "buffering spinner replaces center play button while seeking and titles are standardized"
    );
    record(
        results,
        "buffering spinner replaces center play button while seeking",
        json!({}),
    );
    Ok(())
}
