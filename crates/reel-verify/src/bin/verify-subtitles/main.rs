mod dialog;
mod features;
mod session;
mod subtitles;

use anyhow::Result;
use reel_verify::{root, text, unique_dir};
use serde_json::{json, Value};
use session::{close, ffmpeg, Fixture, Session};
use std::fs;
use std::path::absolute;

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let features = arguments
        .iter()
        .any(|argument| argument == "--player-features");
    let root = root();
    let output = root.join(if features {
        r"src-tauri\target\player-feature-proof"
    } else {
        r"src-tauri\target\subtitle-proof"
    });
    fs::create_dir_all(&output)?;
    let profile = unique_dir(&output, "profile-")?;
    let native = profile.join("native");
    fs::create_dir_all(native.join("mpv"))?;
    fs::write(native.join("mpv").join("mpv.conf"), "ao=null\n")?;
    let executable = absolute(
        arguments
            .iter()
            .find(|argument| !argument.starts_with("--"))
            .map_or_else(|| root.join(r"src-tauri\target\debug\reel.exe"), Into::into),
    )?;
    let fixtures = if features { &profile } else { &output };
    let fixture = Fixture {
        media: fixtures.join("embedded-srt.mkv"),
        srt: fixtures.join("sample.srt"),
        executable,
        profile,
        native,
        output,
        features,
    };
    fs::write(
        &fixture.srt,
        "1\n00:00:00,000 --> 00:00:12,000\nReel subtitle appearance\n",
    )?;
    let source = if features {
        "testsrc2=s=320x180:r=10:d=130"
    } else {
        "color=c=0x18344e:s=1280x720:r=25:d=12"
    };
    let srt = text(&fixture.srt);
    let media = text(&fixture.media);
    let mut arguments = vec![
        "-y",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        source,
        "-i",
        &srt,
    ];
    if features {
        arguments.extend([
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono:d=130",
            "-map",
            "2:a",
            "-c:a",
            "aac",
        ]);
    }
    arguments.extend([
        "-map",
        "0:v",
        "-map",
        "1:0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:s",
        "srt",
        "-metadata:s:s:0",
        "title=Embedded SRT",
        "-disposition:s:0",
        "default",
        &media,
    ]);
    ffmpeg(&arguments)?;

    let mut slot: Option<Session> = None;
    let mut results = Vec::new();
    let outcome = if features {
        features::run(&fixture, &mut slot, &mut results)
    } else {
        subtitles::run(&fixture, &mut slot, &mut results)
    };
    if let Err(error) = &outcome {
        if let Some(session) = slot.as_mut() {
            let _ = session.screenshot("failure.png");
            if !features {
                let details = session
                    .evaluate(
                        "({html:document.body.innerHTML,active:document.activeElement?.outerHTML})",
                    )
                    .unwrap_or(Value::Null);
                fs::write(
                    fixture.output.join("failure.json"),
                    serde_json::to_string_pretty(
                        &json!({ "message": format!("{error:#}"), "details": details }),
                    )?,
                )?;
            }
        }
    }
    close(&mut slot);
    outcome?;
    let mut summary = json!({ "executable": text(&fixture.executable) });
    if features {
        summary["profile"] = text(&fixture.profile).into();
    } else {
        summary["media"] = media.into();
    }
    summary["results"] = results.clone().into();
    fs::write(
        fixture.output.join("results.json"),
        serde_json::to_string_pretty(&summary)?,
    )?;
    if !features {
        for result in &results {
            println!(
                "{}: {}",
                result["status"].as_str().unwrap_or_default(),
                result["check"].as_str().unwrap_or_default()
            );
        }
        println!("Evidence: {}", fixture.output.display());
    }
    Ok(())
}
