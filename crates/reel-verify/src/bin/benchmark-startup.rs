use anyhow::{bail, ensure, Context, Result};
use reel_verify::{delay, expect_same, free_port, num, page_target, text, unique_dir, Cdp, Mpv};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{absolute, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

const USAGE: &str = "Usage: cargo run --manifest-path crates/reel-verify/Cargo.toml --bin benchmark-startup -- baseline.exe candidate.exe output-directory [runs] [startup|ui|queue] [profile]";
const LIMIT: Duration = Duration::from_secs(20);
const FRAMES: &str = "new Promise(resolve => {const start=performance.now();requestAnimationFrame(() => requestAnimationFrame(() => resolve(performance.now()-start)))})";

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Startup,
    Ui,
    Queue,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Startup => "startup",
            Mode::Ui => "ui",
            Mode::Queue => "queue",
        }
    }
}

struct Bench {
    scratch: PathBuf,
    media: PathBuf,
    queue: Vec<String>,
    mode: Mode,
    profile: bool,
}

struct Probe {
    mpv: Mpv,
    failures: u32,
    unavailable: u32,
}

impl Probe {
    fn request(&mut self, command: Value) -> Result<Value> {
        let reply = self.mpv.request(command)?;
        if reply.error == "success" {
            return Ok(reply.data);
        }
        self.failures += 1;
        bail!("mpv: {}", reply.error)
    }

    fn readiness(&mut self, name: &str) -> Result<Value> {
        match self.request(json!(["get_property", name])) {
            Err(error) if error.to_string() == "mpv: property unavailable" => {
                self.unavailable += 1;
                Ok(Value::Null)
            }
            other => other,
        }
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn cpu_ms() -> f64 {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let [mut created, mut exited, mut kernel, mut user] = [zero; 4];
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (ticks(kernel) + ticks(user)) as f64 / 10_000.0
}

fn platform() -> String {
    let mut version: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    version.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
    unsafe { RtlGetVersion(&mut version) };
    format!(
        "windows {}.{}.{} {}",
        version.dwMajorVersion,
        version.dwMinorVersion,
        version.dwBuildNumber,
        std::env::consts::ARCH
    )
}

fn timestamp() -> Result<String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let seconds = now.as_secs();
    let days = (seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let clock = seconds % 86_400;
    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        clock / 3600,
        clock / 60 % 60,
        clock % 60,
        now.subsec_millis()
    ))
}

fn wav() -> Vec<u8> {
    let samples: u32 = 8000 * 20;
    let mut wav = Vec::with_capacity(44 + samples as usize * 2);
    wav.extend(b"RIFF");
    wav.extend((36 + samples * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((samples * 2).to_le_bytes());
    wav.resize(44 + samples as usize * 2, 0);
    wav
}

fn filenames(playlist: &Value) -> Result<Vec<String>> {
    playlist
        .as_array()
        .context("playlist")?
        .iter()
        .map(|entry| {
            entry["filename"]
                .as_str()
                .map(str::to_owned)
                .with_context(|| format!("{entry}"))
        })
        .collect()
}

fn measure(bench: &Bench, executable: &Path, label: &str, iteration: usize) -> Result<Value> {
    let profile = bench.scratch.join(format!("{label}-{iteration}"));
    fs::create_dir_all(&profile)?;
    let port = free_port()?;
    let started_at = timestamp()?;
    let start = Instant::now();
    let mut command = Command::new(executable);
    command
        .arg(&bench.media)
        .current_dir(executable.parent().context("executable folder")?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("APPDATA", profile.join("roaming"))
        .env("REEL_CONFIG_DIR", profile.join("native"))
        .env("WEBVIEW2_USER_DATA_FOLDER", profile.join("webview"));
    if bench.mode != Mode::Startup {
        command.env(
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            format!("--remote-debugging-port={port}"),
        );
    }
    let mut app = command.spawn()?;
    let outcome = trial(bench, &mut app, port, start, started_at, label, iteration);
    let end = Instant::now() + Duration::from_millis(1500);
    while matches!(app.try_wait(), Ok(None)) && Instant::now() < end {
        delay(10);
    }
    if matches!(app.try_wait(), Ok(None)) {
        let _ = app.kill();
        let _ = app.wait();
    }
    outcome
}

fn trial(
    bench: &Bench,
    app: &mut Child,
    port: u16,
    start: Instant,
    started_at: String,
    label: &str,
    iteration: usize,
) -> Result<Value> {
    let mut observer_start = cpu_ms();
    let mut pipe = None;
    while pipe.is_none() && start.elapsed() < LIMIT {
        if let Some(status) = app.try_wait()? {
            bail!("Reel exited {status}");
        }
        match Mpv::connect(app.id(), Duration::from_secs(5)) {
            Ok(mpv) => pipe = Some(mpv),
            Err(_) => delay(10),
        }
    }
    let mpv = pipe.context("mpv control pipe did not open")?;
    let pipe_ready = ms(start);
    let mut probe = Probe {
        mpv,
        failures: 0,
        unavailable: 0,
    };
    let media = text(&bench.media);
    let mut opened = false;
    while start.elapsed() < LIMIT {
        let loaded = probe.readiness("path")?;
        let duration = probe.readiness("duration")?;
        let position = probe.readiness("time-pos")?;
        if loaded == media.as_str()
            && duration
                .as_f64()
                .is_some_and(|duration| (duration - 20.0).abs() < 0.1)
            && position.as_f64().is_some_and(|position| position >= 0.05)
        {
            opened = true;
            break;
        }
        delay(10);
    }
    ensure!(
        opened,
        "The actual sample must be decoded and playing inside the timed region"
    );
    let mut elapsed = ms(start);
    let playback_ready = elapsed;
    let (mut native_ready, mut dom_ready, mut frame_wait) = (None, None, None);
    let (mut transport_trace, mut browser_profile) = (Value::Null, Value::Null);
    let mut debugger = None;
    if bench.mode != Mode::Startup {
        let url = page_target(port)?.context("page debugging target")?;
        let cdp = debugger.insert(Cdp::connect(&url, Duration::from_secs(10))?);
        let mut ready = false;
        while start.elapsed() < LIMIT {
            ready = cdp
                .evaluate(r#"Boolean(document.querySelector("button[aria-label=Queue]"))"#)?
                == true;
            if ready {
                break;
            }
            delay(10);
        }
        ensure!(ready, "the interface did not render the Queue button");
        expect_same(
            &cdp.evaluate(r##"document.querySelector("#audio p")?.textContent.trim()"##)?,
            json!("sample"),
            "audio title",
        )?;
        if bench.mode == Mode::Ui {
            dom_ready = Some(ms(start));
            frame_wait = Some(num(&cdp.evaluate(FRAMES)?)?);
            elapsed = ms(start);
        }
        if bench.profile {
            browser_profile = cdp.evaluate(
                r#"({
        navigation: performance.getEntriesByType("navigation").map(e => e.toJSON()),
        resources: performance.getEntriesByType("resource").map(e => ({name:e.name,duration:e.duration,transferSize:e.transferSize})),
        uiClockMs: performance.now(),
      })"#,
            )?;
        }
        if bench.mode == Mode::Queue {
            cdp.evaluate(r#"document.querySelector("button[aria-label=Queue]").click()"#)?;
            delay(100);
            expect_same(
                &cdp.evaluate(r#"Boolean(document.getElementById("queue"))"#)?,
                json!(true),
                "queue panel",
            )?;
            if bench.profile {
                cdp.evaluate(
                    r#"(() => {
          const original = window.fetch;
          window.__reelTransportTrace = [];
          window.fetch = async (...args) => {
            const url = String(args[0]);
            const started = performance.now();
            try { return await original(...args); }
            finally { if (url.endsWith("/mpv") || url.endsWith("/player_action")) window.__reelTransportTrace.push({name:url.split("/").at(-1),ms:performance.now()-started}); }
          };
        })()"#,
                )?;
            }
            let queue_start = Instant::now();
            observer_start = cpu_ms();
            cdp.evaluate(&format!(
                r##"(() => {{ const r = document.querySelector("#queue").getBoundingClientRect(); return window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {{event:"tauri://drag-drop",payload:{{paths:{},position:{{x:Math.round((r.left + 10) * devicePixelRatio),y:Math.round((r.top + 10) * devicePixelRatio)}}}}}}); }})()"##,
                json!(bench.queue)
            ))?;
            let expected: Vec<String> = std::iter::once(media.clone())
                .chain(bench.queue.iter().cloned())
                .collect();
            let mut playlist = Vec::new();
            while queue_start.elapsed() < LIMIT {
                playlist = filenames(&probe.request(json!(["get_property", "playlist"]))?)?;
                if playlist.len() == expected.len() {
                    break;
                }
                delay(1);
            }
            native_ready = Some(ms(queue_start));
            ensure!(playlist == expected, "queue order: {playlist:?}");
            let names: Vec<String> = expected
                .iter()
                .map(|file| {
                    Path::new(file)
                        .file_stem()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect();
            let names = json!(names);
            let mut visible = false;
            while queue_start.elapsed() < LIMIT {
                visible = cdp.evaluate(r##"[...document.querySelectorAll("#queue li button:first-child")].map(e=>e.textContent.trim())"##)?
                    == names;
                if visible {
                    break;
                }
                delay(1);
            }
            ensure!(visible, "All files must also appear in the rendered queue");
            dom_ready = Some(ms(queue_start));
            frame_wait = Some(num(&cdp.evaluate(FRAMES)?)?);
            elapsed = ms(queue_start);
            if bench.profile {
                delay(50);
                let trace = cdp.evaluate("window.__reelTransportTrace")?;
                let entries = trace.as_array().context("transport trace")?;
                ensure!(
                    !entries.is_empty(),
                    "Profiling must observe actual IPC requests"
                );
                for entry in entries {
                    ensure!(
                        entry["name"].is_string() && entry["ms"].is_number(),
                        "{entry}"
                    );
                }
                transport_trace = trace;
            }
        }
    }
    ensure!(
        probe.failures == probe.unavailable,
        "Only expected startup property-unavailable responses are allowed"
    );
    let observer_cpu = cpu_ms() - observer_start;
    probe.request(json!(["quit"]))?;
    let verified = match bench.mode {
        Mode::Queue => "verified all 50 files in order and displayed",
        Mode::Ui => "verified WAV playing, correct UI title, and two animation frames",
        Mode::Startup => "verified 20s WAV playing",
    };
    println!("{label} {iteration}: {elapsed:.1} ms, {verified}");
    drop(debugger);
    let mut result = json!({
        "label": label,
        "iteration": iteration,
        "startedAt": started_at,
        "processId": app.id(),
        "elapsedMs": elapsed,
        "nativeReadyMs": native_ready,
        "playbackReadyMs": playback_ready,
        "pipeReadyMs": pipe_ready,
        "domReadyMs": dom_ready,
        "frameWaitMs": frame_wait,
        "observerCpuMs": observer_cpu,
        "readinessUnavailable": probe.unavailable,
        "nonSuccessResponses": probe.failures,
        "verified": true,
    });
    if bench.profile {
        result["transportTrace"] = transport_trace;
        result["browserProfile"] = browser_profile;
    }
    if let Some(fields) = result.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    Ok(result)
}

fn sha256(path: &Path) -> Result<String> {
    Ok(Sha256::digest(fs::read(path)?)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [baseline, candidate, output, ..] = arguments.as_slice() else {
        bail!(USAGE);
    };
    let (baseline, candidate, output) =
        (absolute(baseline)?, absolute(candidate)?, absolute(output)?);
    let count = arguments.get(3).map_or("7", String::as_str);
    let mode = match arguments.get(4).map_or("startup", String::as_str) {
        "startup" => Mode::Startup,
        "ui" => Mode::Ui,
        "queue" => Mode::Queue,
        other => bail!("Unknown mode {other}. {USAGE}"),
    };
    let profile = arguments
        .get(5)
        .is_some_and(|argument| argument == "profile");
    let runs: usize = count.parse().with_context(|| USAGE)?;
    ensure!(runs >= if profile { 1 } else { 5 }, USAGE);
    fs::create_dir_all(&output)?;
    let scratch = unique_dir(&output, "startup-")?;
    let media = scratch.join("sample.wav");
    let sample = wav();
    fs::write(&media, &sample)?;
    let queue: Vec<PathBuf> = (0..50)
        .map(|index| scratch.join(format!("track-{index}.wav")))
        .collect();
    if mode == Mode::Queue {
        for file in &queue {
            fs::write(file, &sample)?;
        }
    }
    let bench = Bench {
        scratch,
        media,
        queue: queue.iter().map(|file| text(file)).collect(),
        mode,
        profile,
    };
    let mut measurements = Vec::new();
    let mut failures = Vec::new();
    for iteration in 0..=runs {
        let order = if iteration % 2 == 1 {
            [("candidate", &candidate), ("baseline", &baseline)]
        } else {
            [("baseline", &baseline), ("candidate", &candidate)]
        };
        for (label, executable) in order {
            match measure(&bench, executable, label, iteration) {
                Ok(result) if iteration > 0 => measurements.push(result),
                Ok(_) => {}
                Err(error) => failures.push(format!("{label} {iteration}: {error:#}")),
            }
        }
    }
    let summaries: Vec<Value> = ["baseline", "candidate"]
        .iter()
        .map(|label| {
            let mut values: Vec<f64> = measurements
                .iter()
                .filter(|item| item["label"] == *label)
                .filter_map(|item| item["elapsedMs"].as_f64())
                .collect();
            values.sort_by(f64::total_cmp);
            let mut summary = json!({
                "label": label,
                "runs": values.len(),
                "medianMs": values.get(values.len() / 2),
                "minMs": values.first(),
                "maxMs": values.last(),
            });
            if let Some(fields) = summary.as_object_mut() {
                fields.retain(|_, value| !value.is_null());
            }
            summary
        })
        .collect();
    let metric = match mode {
        Mode::Queue => "Drop 50 audio files until verified in mpv, displayed by name and order, and two animation frames",
        Mode::Ui => "Process launch to verified audio playback, correct UI title, and two animation frames",
        Mode::Startup => "Process launch to verified command-line audio playback",
    };
    let report = json!({
        "platform": platform(),
        "logicalCpus": std::thread::available_parallelism().map_or(0, usize::from),
        "baselineSha256": sha256(&baseline)?,
        "candidateSha256": sha256(&candidate)?,
        "transportProfile": profile,
        "metric": metric,
        "units": "ms",
        "warmupPairs": 1,
        "freshProfilePerRun": true,
        "pollIntervalMs": if mode == Mode::Queue { 1 } else { 10 },
        "measurements": measurements,
        "summaries": summaries,
        "failures": failures,
    });
    let suffix = if profile { "-profile" } else { "" };
    fs::write(
        output.join(format!("{}{suffix}.json", mode.name())),
        serde_json::to_string_pretty(&report)?,
    )?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({ "summaries": summaries, "failures": failures }))?
    );
    ensure!(failures.is_empty(), "{} trials failed", failures.len());
    ensure!(
        summaries.iter().all(|item| item["runs"] == runs),
        "every executable must finish {runs} measured runs"
    );
    Ok(())
}
