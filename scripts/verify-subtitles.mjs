import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const output = path.join(root, "src-tauri/target/subtitle-proof");
await mkdir(output, { recursive: true });
const profile = await mkdtemp(path.join(output, "profile-"));
const executable = path.resolve(
  process.argv[2] ?? path.join(root, "src-tauri/target/debug/reel.exe"),
);
const media = path.join(output, "embedded-srt.mkv");
const srt = path.join(output, "sample.srt");
await writeFile(
  srt,
  "1\n00:00:00,000 --> 00:00:12,000\nReel subtitle appearance\n",
);
const generated = spawnSync(
  "ffmpeg",
  [
    "-y",
    "-loglevel",
    "error",
    "-f",
    "lavfi",
    "-i",
    "color=c=0x18344e:s=1280x720:r=25:d=12",
    "-i",
    srt,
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
    media,
  ],
  { encoding: "utf8", windowsHide: true },
);
assert.equal(generated.status, 0, generated.stderr);

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(action, label, timeout = 20000) {
  const end = Date.now() + timeout;
  let failure;
  while (Date.now() < end) {
    try {
      const result = await action();
      if (result) return result;
    } catch (error) {
      failure = error;
    }
    await delay(100);
  }
  throw new Error(`Timed out: ${label}`, { cause: failure });
}

function rpc(transport, send, eventName, decode) {
  let id = 0;
  const pending = new Map();
  const handle = (event) => {
    for (const message of decode(event)) {
      const entry = pending.get(message.id ?? message.request_id);
      if (!entry) continue;
      clearTimeout(entry.timer);
      pending.delete(message.id ?? message.request_id);
      entry.resolve(message);
    }
  };
  if (transport.addEventListener) transport.addEventListener(eventName, handle);
  else transport.on(eventName, handle);
  return (command) =>
    new Promise((resolve, reject) => {
      const current = ++id;
      const timer = setTimeout(() => {
        pending.delete(current);
        reject(new Error(`RPC timeout: ${JSON.stringify(command)}`));
      }, 8000);
      pending.set(current, { resolve, timer });
      send(command, current);
    });
}

async function launch() {
  const server = net.createServer();
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const port = server.address().port;
  await new Promise((resolve) => server.close(resolve));
  const app = spawn(executable, [media], {
    cwd: path.dirname(executable),
    windowsHide: true,
    stdio: "ignore",
    env: {
      ...process.env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      WEBVIEW2_USER_DATA_FOLDER: profile,
      APPDATA: path.join(profile, "roaming"),
    },
  });
  app.on("error", (error) => {
    throw error;
  });
  let ws;
  let pipe;
  try {
    const target = await until(async () => {
      const targets = await fetch(`http://127.0.0.1:${port}/json/list`).then(
        (r) => r.json(),
      );
      return targets.find(
        (target) => target.type === "page" && target.webSocketDebuggerUrl,
      );
    }, "native WebView2 debugging endpoint");
    ws = new WebSocket(target.webSocketDebuggerUrl);
    await once(ws, "open");
    const cdp = rpc(
      ws,
      (command, id) => ws.send(JSON.stringify({ ...command, id })),
      "message",
      (event) => [JSON.parse(event.data)],
    );
    const evaluate = async (expression) => {
      const response = await cdp({
        method: "Runtime.evaluate",
        params: { expression, awaitPromise: true, returnByValue: true },
      });
      assert.ok(
        !response.result.exceptionDetails,
        JSON.stringify(response.result.exceptionDetails),
      );
      return response.result.result.value;
    };
    await until(
      () => evaluate('Boolean(document.querySelector("#controls"))'),
      "bundled React frontend",
    );
    await until(async () => {
      const candidate = net.createConnection(`\\\\.\\pipe\\reel-${app.pid}`);
      try {
        await once(candidate, "connect");
        pipe = candidate;
        return true;
      } catch {
        candidate.destroy();
        return false;
      }
    }, "mpv control pipe");
    let buffer = "";
    const request = rpc(
      pipe,
      (command, id) =>
        pipe.write(JSON.stringify({ command, request_id: id }) + "\n"),
      "data",
      (chunk) => {
        buffer += chunk.toString();
        const lines = buffer.split("\n");
        buffer = lines.pop();
        return lines.filter(Boolean).map((line) => JSON.parse(line));
      },
    );
    const mpv = async (...command) => {
      const response = await request(command);
      assert.equal(
        response.error,
        "success",
        JSON.stringify({ command, response }),
      );
      return response.data;
    };
    await until(
      async () => (await mpv("get_property", "path")) === media,
      "frontend opens command-line MKV",
    );
    await mpv("set_property", "pause", true);
    await mpv("seek", 1, "absolute+exact");
    await until(
      async () =>
        (await mpv("get_property", "sub-text"))?.includes(
          "Reel subtitle appearance",
        ),
      "embedded SRT rendering",
    );
    async function click(selector, text) {
      await delay(180);
      const point = await until(
        () =>
          evaluate(`(() => {
        const element = [...document.querySelectorAll(${JSON.stringify(selector)})].find(e => ${text ? `e.textContent.trim() === ${JSON.stringify(text)}` : "true"});
        if (!element) return null;
        const r = element.getBoundingClientRect();
        return { x: r.x + r.width/2, y: r.y + r.height/2 };
      })()`),
        `element ${selector} ${text ?? ""}`,
      );
      for (const type of ["mousePressed", "mouseReleased"]) {
        await cdp({
          method: "Input.dispatchMouseEvent",
          params: { type, ...point, button: "left", clickCount: 1 },
        });
      }
      await delay(100);
    }
    async function key(selector, key, code) {
      await evaluate(
        `document.querySelector(${JSON.stringify(selector)}).focus()`,
      );
      for (const type of ["keyDown", "keyUp"]) {
        await cdp({
          method: "Input.dispatchKeyEvent",
          params: { type, key, windowsVirtualKeyCode: code },
        });
      }
    }
    async function appearance() {
      await click('button[aria-label="Subtitles and audio"]');
      await screenshot("track-menu.png");
      await click('[role="menuitem"]', "Appearance…");
      await until(
        () => evaluate('Boolean(document.querySelector("[role=dialog]"))'),
        "appearance dialog",
      );
    }
    async function screenshot(name) {
      const response = await cdp({
        method: "Page.captureScreenshot",
        params: { format: "png" },
      });
      await writeFile(
        path.join(output, name),
        Buffer.from(response.result.data, "base64"),
      );
    }
    return {
      app,
      ws,
      pipe,
      evaluate,
      cdp,
      mpv,
      click,
      key,
      appearance,
      screenshot,
    };
  } catch (error) {
    pipe?.destroy();
    ws?.close();
    app.kill();
    throw error;
  }
}

async function close(session) {
  session.pipe.destroy();
  try {
    await session.evaluate(
      'document.querySelector("button[aria-label=Close]").click()',
    );
  } catch {
    /* The window may close before CDP responds. */
  }
  session.ws.close();
  if (session.app.exitCode === null) {
    await Promise.race([once(session.app, "exit"), delay(5000)]);
    if (session.app.exitCode === null) session.app.kill();
  }
}

const results = [];
let session;
try {
  session = await launch();
  const { mpv, click, key, evaluate } = session;
  const tracks = await mpv("get_property", "track-list");
  assert.ok(
    tracks.some(
      (track) =>
        track.type === "sub" && track.codec === "subrip" && !track.external,
    ),
  );
  results.push({
    check: "native startup loads an embedded SRT track",
    status: "PASS",
    tracks,
  });
  await until(
    async () => (await mpv("get_property", "sub-font-size")) === 42,
    "default subtitle size",
  );
  await mpv("screenshot-to-file", path.join(output, "before.png"), "subtitles");
  await session.appearance();
  await session.screenshot("popover-open.png");
  await click(
    'button[aria-labelledby="subtitle-font-label subtitle-font-value"]',
  );
  await session.screenshot("font-open.png");
  await click('[role="menuitemradio"]', "Consolas");
  await key('[role=slider][aria-label="Text size"]', "End", 35);
  await key('[role=slider][aria-label="Outline thickness"]', "End", 35);
  await key('[role=slider][aria-label="Vertical position"]', "Home", 36);
  for (let i = 0; i < 7; i++)
    await key('[role=slider][aria-label="Vertical position"]', "PageUp", 33);
  await click('button[aria-label="Text color: Yellow"]');
  await click('button[aria-label="Outline color: Black"]');
  const expected = {
    "sub-font": "Consolas",
    "sub-font-size": 72,
    "sub-color": "#FFE066",
    "sub-border-size": 6,
    "sub-border-color": "#000000",
    "sub-pos": 70,
  };
  const actual = {};
  for (const [name, value] of Object.entries(expected)) {
    await until(async () => {
      actual[name] = await mpv("get_property", name);
      if (typeof value === "string" && value.startsWith("#")) {
        const color = actual[name].toUpperCase().replace(/^#/, "");
        const rgb = value.slice(1);
        return [rgb, rgb + "FF", "FF" + rgb].includes(color);
      }
      return actual[name] === value;
    }, `UI reaches mpv: ${name}`);
  }
  results.push({
    check:
      "all six settings reach the native mpv process through UI interaction",
    status: "PASS",
    actual,
  });
  const bounds = await evaluate(
    '(() => { const p=document.querySelector("[data-slot=popover-content]"); const r=p.getBoundingClientRect(); return {width:r.width,height:r.height,scrollHeight:p.scrollHeight,clientHeight:p.clientHeight,overlay:!!document.querySelector("[data-slot=dialog-overlay]")}; })()',
  );
  assert.equal(bounds.width, 300);
  assert.ok(
    bounds.height < 360 &&
      bounds.scrollHeight <= bounds.clientHeight &&
      !bounds.overlay,
  );
  results.push({
    check:
      "appearance uses a compact 300px popover without scrolling or a modal overlay",
    status: "PASS",
    bounds,
  });
  await delay(300);
  await session.screenshot("appearance-dialog.png");
  await mpv("screenshot-to-file", path.join(output, "after.png"), "subtitles");
  const saved = await evaluate('localStorage.getItem("subtitle-appearance")');
  assert.equal(JSON.parse(saved).size, 72);
  await close(session);
  session = undefined;
  session = await launch();
  await until(
    async () => (await session.mpv("get_property", "sub-font-size")) === 72,
    "saved size restored after process restart",
  );
  await until(
    async () => (await session.mpv("get_property", "sub-pos")) === 70,
    "saved position restored after process restart",
  );
  assert.equal(
    await session.evaluate('localStorage.getItem("subtitle-appearance")'),
    saved,
  );
  results.push({
    check: "saved appearance survives a real application restart",
    status: "PASS",
    saved: JSON.parse(saved),
  });
  await session.appearance();
  await session.click('button[aria-label="Reset to defaults"]');
  await until(
    async () =>
      (await session.mpv("get_property", "sub-font-size")) === 42 &&
      (await session.mpv("get_property", "sub-pos")) === 100,
    "reset reaches mpv",
  );
  results.push({ check: "reset restores native defaults", status: "PASS" });
  await session.screenshot("appearance-compact.png");
  await session.click('button[aria-label="Close subtitle appearance"]');
  await until(
    () =>
      session.evaluate(
        'document.activeElement?.getAttribute("aria-label") === "Subtitles and audio"',
      ),
    "focus restored to subtitles button",
  );
  results.push({
    check: "closing the popover restores keyboard focus",
    status: "PASS",
  });
  const controls = await session.evaluate(
    '(() => { const p=document.getElementById("controls"); const r=p.getBoundingClientRect(); return {width:r.width,height:r.height}; })()',
  );
  assert.equal(controls.width, 640);
  assert.ok(controls.height <= 84);
  results.push({
    check: "playback controls fit within 640 by 84 pixels",
    status: "PASS",
    controls,
  });
  await session.screenshot("controls-compact.png");
  await session.mpv("sub-add", srt, "select");
  await until(
    async () =>
      (await session.mpv("get_property", "track-list")).some(
        (track) => track.type === "sub" && track.external && track.selected,
      ),
    "external SRT selected",
  );
  await until(
    async () =>
      (await session.mpv("get_property", "sub-text"))?.includes(
        "Reel subtitle appearance",
      ),
    "external SRT renders",
  );
  results.push({
    check: "standalone SRT loads and renders with appearance settings active",
    status: "PASS",
  });
  for (const name of ["before.png", "after.png"])
    assert.ok((await readFile(path.join(output, name))).length > 1000);
  const pixels = (name) => {
    const decoded = spawnSync(
      "ffmpeg",
      [
        "-loglevel",
        "error",
        "-i",
        path.join(output, name),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-",
      ],
      { maxBuffer: 8 * 1024 * 1024, windowsHide: true },
    );
    assert.equal(decoded.status, 0);
    let count = 0,
      top = 720,
      bottom = 0;
    for (let i = 0; i < decoded.stdout.length; i += 3) {
      const [r, g, b] = decoded.stdout.subarray(i, i + 3);
      if (r > 160 && g > 140 && (name === "before.png" ? b > 140 : b < 140)) {
        count++;
        const y = Math.floor(i / 3 / 1280);
        top = Math.min(top, y);
        bottom = Math.max(bottom, y);
      }
    }
    return { count, top, bottom, height: bottom - top + 1 };
  };
  const before = pixels("before.png"),
    after = pixels("after.png");
  assert.ok(
    before.count > 100 && after.count > 100,
    "screenshots contain white baseline and yellow customized glyphs",
  );
  assert.ok(after.height > before.height, "customized text is larger");
  assert.ok(after.top < before.top, "customized text moved higher");
  results.push({
    check:
      "rendered subtitle pixels change color, grow larger, and move higher",
    status: "PASS",
    before,
    after,
  });
  await writeFile(
    path.join(output, "results.json"),
    JSON.stringify({ executable, media, results }, null, 2),
  );
  for (const result of results)
    console.log(`${result.status}: ${result.check}`);
  console.log(`Evidence: ${output}`);
} catch (error) {
  if (session) {
    await session.screenshot("failure.png").catch(() => {});
    const details = await session
      .evaluate(
        "({html:document.body.innerHTML,active:document.activeElement?.outerHTML})",
      )
      .catch(() => null);
    await writeFile(
      path.join(output, "failure.json"),
      JSON.stringify({ message: String(error), details }, null, 2),
    );
  }
  throw error;
} finally {
  if (session) await close(session);
}
