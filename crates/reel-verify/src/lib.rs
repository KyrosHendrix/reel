use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tungstenite::{Message, WebSocket};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("reel-verify lives two levels below the repository root")
        .to_path_buf()
}

pub fn delay(ms: u64) {
    sleep(Duration::from_millis(ms));
}

pub fn until<T>(label: &str, mut action: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let end = Instant::now() + Duration::from_secs(20);
    let mut failure = None;
    while Instant::now() < end {
        match action() {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => {}
            Err(error) => failure = Some(error),
        }
        delay(100);
    }
    let timeout = format!("Timed out: {label}");
    Err(match failure {
        Some(cause) => cause.context(timeout),
        None => anyhow::anyhow!(timeout),
    })
}

pub fn wait(label: &str, mut condition: impl FnMut() -> Result<bool>) -> Result<()> {
    until(label, || Ok(condition()?.then_some(())))
}

pub fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| same(a, b)))
        }
        _ => left == right,
    }
}

pub fn expect_same(actual: &Value, expected: Value, label: &str) -> Result<()> {
    ensure!(
        same(actual, &expected),
        "{label}: expected {expected}, got {actual}"
    );
    Ok(())
}

pub fn num(value: &Value) -> Result<f64> {
    value
        .as_f64()
        .with_context(|| format!("expected a number, got {value}"))
}

pub fn js(text: &str) -> String {
    Value::from(text).to_string()
}

pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn free_port() -> Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

pub fn unique_dir(parent: &Path, prefix: &str) -> Result<PathBuf> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let directory = parent.join(format!("{prefix}{}-{nanos}", std::process::id()));
    std::fs::create_dir(&directory)?;
    Ok(directory)
}

pub fn page_target(port: u16) -> Result<Option<String>> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(
        stream,
        "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )?;
    let mut reader = BufReader::new(stream);
    let mut length = None;
    loop {
        let mut line = String::new();
        ensure!(
            reader.read_line(&mut line)? > 0,
            "debugging endpoint closed early"
        );
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = Some(value.trim().parse()?);
            }
        }
    }
    let mut body = vec![0; length.context("debugging endpoint sent no Content-Length")?];
    reader.read_exact(&mut body)?;
    let targets: Value = serde_json::from_slice(&body)?;
    Ok(targets
        .as_array()
        .context("debugging targets")?
        .iter()
        .filter(|target| target["type"] == "page")
        .find_map(|target| target["webSocketDebuggerUrl"].as_str().map(str::to_owned)))
}

pub struct Cdp {
    socket: WebSocket<TcpStream>,
    next: u64,
    timeout: Duration,
}

impl Cdp {
    pub fn connect(url: &str, timeout: Duration) -> Result<Self> {
        let address = url
            .strip_prefix("ws://")
            .and_then(|rest| rest.split('/').next())
            .with_context(|| format!("unexpected debugger URL {url}"))?;
        let stream = TcpStream::connect(address)?;
        stream.set_read_timeout(Some(timeout))?;
        let (socket, _) =
            tungstenite::client(url, stream).map_err(|error| anyhow::anyhow!("{error}"))?;
        Ok(Self {
            socket,
            next: 0,
            timeout,
        })
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        let command = json!({ "id": id, "method": method, "params": params });
        self.socket.send(Message::text(command.to_string()))?;
        let end = Instant::now() + self.timeout;
        while Instant::now() < end {
            let Message::Text(reply) = self
                .socket
                .read()
                .with_context(|| format!("RPC timeout: {command}"))?
            else {
                continue;
            };
            let reply: Value = serde_json::from_str(reply.as_str())?;
            if reply["id"] == id {
                ensure!(reply["error"].is_null(), "{command}: {}", reply["error"]);
                return Ok(reply["result"].clone());
            }
        }
        bail!("RPC timeout: {command}")
    }

    pub fn evaluate(&mut self, expression: &str) -> Result<Value> {
        let response = self.call(
            "Runtime.evaluate",
            json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
        )?;
        ensure!(response["result"].is_object(), "{response}");
        ensure!(
            response["exceptionDetails"].is_null(),
            "{}",
            response["exceptionDetails"]
        );
        Ok(response["result"]["value"].clone())
    }
}

pub struct Reply {
    pub error: String,
    pub data: Value,
}

pub struct Mpv {
    pipe: File,
    buffer: Vec<u8>,
    next: u64,
    timeout: Duration,
}

impl Mpv {
    pub fn connect(pid: u32, timeout: Duration) -> io::Result<Self> {
        let pipe = OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!(r"\\.\pipe\reel-{pid}"))?;
        Ok(Self {
            pipe,
            buffer: Vec::new(),
            next: 0,
            timeout,
        })
    }

    pub fn request(&mut self, command: Value) -> Result<Reply> {
        self.next += 1;
        let id = self.next;
        let mut line = json!({ "command": command, "request_id": id }).to_string();
        line.push('\n');
        self.pipe.write_all(line.as_bytes())?;
        let end = Instant::now() + self.timeout;
        loop {
            let line = self
                .line(end)
                .with_context(|| format!("RPC timeout: {command}"))?;
            let reply: Value = serde_json::from_slice(&line)?;
            if reply["request_id"] == id {
                return Ok(Reply {
                    error: reply["error"].as_str().unwrap_or_default().to_owned(),
                    data: reply["data"].clone(),
                });
            }
        }
    }

    pub fn call(&mut self, command: Value) -> Result<Value> {
        let reply = self.request(command.clone())?;
        ensure!(
            reply.error == "success",
            "{}",
            json!({ "command": command, "response": { "error": reply.error, "data": reply.data } })
        );
        Ok(reply.data)
    }

    pub fn get(&mut self, name: &str) -> Result<Value> {
        self.call(json!(["get_property", name]))
    }

    fn line(&mut self, end: Instant) -> Result<Vec<u8>> {
        loop {
            if let Some(index) = self.buffer.iter().position(|&byte| byte == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=index).collect();
                if line.len() > 1 {
                    return Ok(line);
                }
                continue;
            }
            let mut available = 0;
            let peeked = unsafe {
                PeekNamedPipe(
                    self.pipe.as_raw_handle(),
                    null_mut(),
                    0,
                    null_mut(),
                    &mut available,
                    null_mut(),
                )
            };
            if peeked == 0 {
                return Err(io::Error::last_os_error().into());
            }
            if available == 0 {
                ensure!(Instant::now() < end, "no reply before the deadline");
                sleep(Duration::from_micros(500));
                continue;
            }
            let start = self.buffer.len();
            self.buffer.resize(start + available as usize, 0);
            let read = self.pipe.read(&mut self.buffer[start..])?;
            self.buffer.truncate(start + read);
        }
    }
}
