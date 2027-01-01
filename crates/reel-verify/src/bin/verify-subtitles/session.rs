use anyhow::{ensure, Context, Result};
use base64::Engine;
use reel_verify::{delay, free_port, js, num, page_target, same, text, until, wait, Cdp, Mpv};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Fixture {
    pub executable: PathBuf,
    pub profile: PathBuf,
    pub native: PathBuf,
    pub output: PathBuf,
    pub media: PathBuf,
    pub srt: PathBuf,
    pub features: bool,
}

pub struct Session {
    pub app: Child,
    cdp: Cdp,
    mpv: Mpv,
    output: PathBuf,
}

pub fn record(results: &mut Vec<Value>, check: &str, detail: Value) {
    let mut entry = json!({ "check": check, "status": "PASS" });
    if let (Some(entry), Value::Object(detail)) = (entry.as_object_mut(), detail) {
        entry.extend(detail);
    }
    results.push(entry);
}

impl Session {
    pub fn launch(fixture: &Fixture, paths: &[PathBuf], expected: &Path) -> Result<Self> {
        let port = free_port()?;
        let mut app = Command::new(&fixture.executable)
            .args(paths)
            .current_dir(fixture.executable.parent().context("executable folder")?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env(
                "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
                format!("--remote-debugging-port={port}"),
            )
            .env("WEBVIEW2_USER_DATA_FOLDER", &fixture.profile)
            .env("APPDATA", fixture.profile.join("roaming"))
            .env("REEL_CONFIG_DIR", &fixture.native)
            .spawn()
            .with_context(|| format!("launch {}", fixture.executable.display()))?;
        match Self::attach(&app, port, fixture.features, &text(expected)) {
            Ok((cdp, mpv)) => Ok(Self {
                app,
                cdp,
                mpv,
                output: fixture.output.clone(),
            }),
            Err(error) => {
                let _ = app.kill();
                Err(error)
            }
        }
    }

    fn attach(app: &Child, port: u16, features: bool, expected: &str) -> Result<(Cdp, Mpv)> {
        let url = until("native WebView2 debugging endpoint", || page_target(port))?;
        let mut cdp = Cdp::connect(&url, Duration::from_secs(8))?;
        wait("bundled Rust frontend", || {
            Ok(cdp.evaluate(r##"Boolean(document.querySelector("#controls"))"##)? == true)
        })?;
        let mut mpv = until("mpv control pipe", || {
            Ok(Mpv::connect(app.id(), Duration::from_secs(8)).ok())
        })?;
        wait("mpv loads the expected media", || {
            Ok(mpv.get("path")? == expected && num(&mpv.get("duration")?)? > 0.0)
        })?;
        if !features {
            mpv.call(json!(["set_property", "pause", true]))?;
            mpv.call(json!(["seek", 1, "absolute+exact"]))?;
            wait("embedded SRT rendering", || {
                Ok(mpv
                    .get("sub-text")?
                    .as_str()
                    .is_some_and(|text| text.contains("Reel subtitle appearance")))
            })?;
        }
        Ok((cdp, mpv))
    }

    pub fn evaluate(&mut self, expression: &str) -> Result<Value> {
        self.cdp.evaluate(expression)
    }

    pub fn truth(&mut self, expression: &str) -> Result<bool> {
        Ok(self.evaluate(expression)? == true)
    }

    pub fn cdp(&mut self, method: &str, params: Value) -> Result<Value> {
        self.cdp.call(method, params)
    }

    pub fn mpv(&mut self, command: Value) -> Result<Value> {
        self.mpv.call(command)
    }

    pub fn get(&mut self, name: &str) -> Result<Value> {
        self.mpv.get(name)
    }

    pub fn is(&mut self, name: &str, expected: &Value) -> Result<bool> {
        Ok(same(&self.get(name)?, expected))
    }

    pub fn property(&mut self, name: &str, expected: Value) -> Result<()> {
        wait(&format!("{name} = {expected}"), || self.is(name, &expected))
    }

    pub fn invoke(&mut self, action: Value) -> Result<Value> {
        self.evaluate(&format!(
            r#"window.__TAURI__.core.invoke("player_action", {{action:{action}}})"#
        ))
    }

    pub fn resize(&mut self, width: f64, height: f64) -> Result<Value> {
        self.evaluate(&format!("window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize({width}, {height}))"))
    }

    pub fn click(&mut self, selector: &str, label: Option<&str>) -> Result<()> {
        delay(180);
        let filter = label.map_or("true".to_owned(), |label| {
            format!("e.textContent.trim() === {}", js(label))
        });
        let expression = format!(
            "(() => {{
        const element = [...document.querySelectorAll({})].find(e => {filter});
        if (!element) return null;
        const r = element.getBoundingClientRect();
        return {{ x: r.x + r.width/2, y: r.y + r.height/2 }};
      }})()",
            js(selector)
        );
        let center = until(
            &format!("element {selector} {}", label.unwrap_or("")),
            || {
                let center = self.evaluate(&expression)?;
                Ok((!center.is_null()).then_some(center))
            },
        )?;
        let (x, y) = (num(&center["x"])?, num(&center["y"])?);
        for kind in ["mousePressed", "mouseReleased"] {
            self.cdp(
                "Input.dispatchMouseEvent",
                json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 }),
            )?;
        }
        delay(100);
        Ok(())
    }

    pub fn mouse(&mut self, x: f64, y: f64) -> Result<()> {
        self.cdp(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x, "y": y }),
        )?;
        Ok(())
    }

    pub fn pointer(&mut self, kind: &str, (x, y): (f64, f64), held: bool) -> Result<()> {
        let button = if kind == "mouseMoved" && !held {
            "none"
        } else {
            "left"
        };
        self.cdp(
            "Input.dispatchMouseEvent",
            json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": u8::from(held), "clickCount": 1 }),
        )?;
        delay(60);
        Ok(())
    }

    pub fn stroke(&mut self, key: &str, code: u32, typed: Option<&str>) -> Result<()> {
        for kind in ["keyDown", "keyUp"] {
            let mut params = json!({ "type": kind, "key": key, "windowsVirtualKeyCode": code });
            if let (Some(typed), "keyDown") = (typed, kind) {
                params["text"] = typed.into();
            }
            self.cdp("Input.dispatchKeyEvent", params)?;
        }
        Ok(())
    }

    pub fn key(&mut self, selector: &str, key: &str, code: u32) -> Result<()> {
        self.stroke("Tab", 9, None)?;
        self.evaluate(&format!(
            "document.activeElement?.blur(); document.querySelector({}).focus()",
            js(selector)
        ))?;
        self.stroke(key, code, (key == "Enter").then_some("\r"))
    }

    pub fn appearance(&mut self) -> Result<()> {
        self.click(r#"button[aria-label="Subtitles and audio"]"#, None)?;
        self.screenshot("track-menu.png")?;
        self.click(r#"[role="menuitem"]"#, Some("Appearance…"))?;
        wait("appearance dialog", || {
            self.truth(r#"Boolean(document.querySelector("[role=dialog]"))"#)
        })
    }

    pub fn screenshot(&mut self, name: &str) -> Result<()> {
        let response = self.cdp("Page.captureScreenshot", json!({ "format": "png" }))?;
        let data = response["data"]
            .as_str()
            .with_context(|| response.to_string())?;
        fs::write(
            self.output.join(name),
            base64::engine::general_purpose::STANDARD.decode(data)?,
        )?;
        Ok(())
    }

    pub fn close(self) {
        let Self {
            mut app,
            mut cdp,
            mpv,
            ..
        } = self;
        drop(mpv);
        let _ = cdp.evaluate(r#"document.querySelector("button[aria-label=Close]").click()"#);
        drop(cdp);
        let end = Instant::now() + Duration::from_secs(5);
        while matches!(app.try_wait(), Ok(None)) && Instant::now() < end {
            delay(50);
        }
        if matches!(app.try_wait(), Ok(None)) {
            let _ = app.kill();
            let _ = app.wait();
        }
    }
}

pub fn close(slot: &mut Option<Session>) {
    if let Some(session) = slot.take() {
        session.close();
    }
}

pub fn ffmpeg(arguments: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("ffmpeg")
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .context("run ffmpeg")?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}
