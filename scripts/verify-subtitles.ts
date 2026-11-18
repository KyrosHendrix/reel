import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { z } from "zod";

const cdpMessage = z.object({
  id: z.number().optional(),
  result: z
    .object({
      result: z.object({ value: z.unknown().optional() }).optional(),
      exceptionDetails: z.unknown().optional(),
      data: z.string().optional(),
    })
    .optional(),
});
const mpvMessage = z.object({
  request_id: z.number().optional(),
  error: z.string().optional(),
  data: z.unknown().optional(),
});
const debugTargets = z.array(
  z.object({ type: z.string(), webSocketDebuggerUrl: z.string().optional() }),
);
const trackList = z.array(
  z.looseObject({
    type: z.string(),
    codec: z.string().optional(),
    external: z.boolean().optional(),
    selected: z.boolean().optional(),
  }),
);
const point = z.object({ x: z.number(), y: z.number() });
const size = z.object({ width: z.number(), height: z.number() });
const popoverBounds = size.extend({
  scrollHeight: z.number(),
  clientHeight: z.number(),
  overlay: z.boolean(),
});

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

const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
/** Polls `action` until it returns a truthy value, or throws after `timeout` ms. */
async function until<T>(
  action: () => T | Promise<T>,
  label: string,
  timeout = 20000,
) {
  const end = Date.now() + timeout;
  let failure: unknown;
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

/** Matches responses to requests by id over a transport that the caller wires to `receive`. */
function rpc<Command, Message extends { id?: number; request_id?: number }>(
  send: (command: Command, id: number) => void,
) {
  let id = 0;
  const pending = new Map<
    number,
    {
      resolve: (message: Message) => void;
      timer: ReturnType<typeof setTimeout>;
    }
  >();
  const receive = (messages: Message[]) => {
    for (const message of messages) {
      const key = message.id ?? message.request_id;
      if (key === undefined) continue;
      const entry = pending.get(key);
      if (!entry) continue;
      clearTimeout(entry.timer);
      pending.delete(key);
      entry.resolve(message);
    }
  };
  const call = (command: Command) =>
    new Promise<Message>((resolve, reject) => {
      const current = ++id;
      const timer = setTimeout(() => {
        pending.delete(current);
        reject(new Error(`RPC timeout: ${JSON.stringify(command)}`));
      }, 8000);
      pending.set(current, { resolve, timer });
      send(command, current);
    });
  return { call, receive };
}

/** Starts Reel on the sample media and connects to its webview debugger and mpv pipe. */
async function launch() {
  const server = net.createServer();
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const port = address.port;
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
      REEL_CONFIG_DIR: path.join(profile, "native"),
    },
  });
  app.on("error", (error) => {
    throw error;
  });
  let ws: WebSocket | undefined;
  let pipe: net.Socket | undefined;
  try {
    const debuggerUrl = await until(async () => {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`);
      return debugTargets
        .parse(await response.json())
        .find((target) => target.type === "page" && target.webSocketDebuggerUrl)
        ?.webSocketDebuggerUrl;
    }, "native WebView2 debugging endpoint");
    const socket = new WebSocket(debuggerUrl);
    ws = socket;
    await once(socket, "open");
    const cdpRpc = rpc<
      { method: string; params: Record<string, unknown> },
      z.infer<typeof cdpMessage>
    >((command, id) => socket.send(JSON.stringify({ ...command, id })));
    socket.addEventListener("message", (event) =>
      cdpRpc.receive([cdpMessage.parse(JSON.parse(event.data))]),
    );
    const cdp = cdpRpc.call;
    /** Evaluates an expression in the webview and returns its value. */
    const evaluate = async (expression: string) => {
      const response = await cdp({
        method: "Runtime.evaluate",
        params: { expression, awaitPromise: true, returnByValue: true },
      });
      assert.ok(response.result?.result, JSON.stringify(response));
      assert.ok(
        !response.result.exceptionDetails,
        JSON.stringify(response.result.exceptionDetails),
      );
      return response.result.result.value;
    };
    await until(
      () => evaluate('Boolean(document.querySelector("#controls"))'),
      "bundled Rust frontend",
    );
    const control = await until(async () => {
      const candidate = net.createConnection(`\\\\.\\pipe\\reel-${app.pid}`);
      try {
        await once(candidate, "connect");
        return candidate;
      } catch {
        candidate.destroy();
        return null;
      }
    }, "mpv control pipe");
    pipe = control;
    let buffer = "";
    const mpvRpc = rpc<unknown[], z.infer<typeof mpvMessage>>((command, id) =>
      control.write(JSON.stringify({ command, request_id: id }) + "\n"),
    );
    control.on("data", (chunk) => {
      buffer += chunk.toString();
      const lines = buffer.split("\n");
      buffer = lines.pop() ?? "";
      mpvRpc.receive(
        lines.filter(Boolean).map((line) => mpvMessage.parse(JSON.parse(line))),
      );
    });
    /** Sends an mpv IPC command and returns its data, failing unless mpv reports success. */
    const mpv = async (...command: unknown[]) => {
      const response = await mpvRpc.call(command);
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
        String(await mpv("get_property", "sub-text")).includes(
          "Reel subtitle appearance",
        ),
      "embedded SRT rendering",
    );
    /** Clicks the centre of the first matching element with real mouse events. */
    async function click(selector: string, text?: string) {
      await delay(180);
      const center = await until(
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
          params: {
            type,
            ...point.parse(center),
            button: "left",
            clickCount: 1,
          },
        });
      }
      await delay(100);
    }
    /** Focuses the element and presses one key through CDP. */
    async function key(selector: string, key: string, code: number) {
      await evaluate(
        `document.querySelector(${JSON.stringify(selector)}).focus()`,
      );
      for (const type of ["keyDown", "keyUp"]) {
        await cdp({
          method: "Input.dispatchKeyEvent",
          params: { type, key, windowsVirtualKeyCode: code, ...(key === "Enter" && type === "keyDown" ? {text: "\r"} : {}) },
        });
      }
    }
    /** Opens the subtitle appearance popover from the track menu. */
    async function appearance() {
      await click('button[aria-label="Subtitles and audio"]');
      await screenshot("track-menu.png");
      await click('[role="menuitem"]', "Appearance…");
      await until(
        () => evaluate('Boolean(document.querySelector("[role=dialog]"))'),
        "appearance dialog",
      );
    }
    /** Saves a PNG of the webview into the evidence folder. */
    async function screenshot(name: string) {
      const response = await cdp({
        method: "Page.captureScreenshot",
        params: { format: "png" },
      });
      const data = response.result?.data;
      assert.ok(data, JSON.stringify(response));
      await writeFile(path.join(output, name), Buffer.from(data, "base64"));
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

type Session = Awaited<ReturnType<typeof launch>>;

/** Closes the window through the UI, then kills the process if it lingers. */
async function close(session: Session) {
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

const results: { check: string; status: "PASS"; [detail: string]: unknown }[] =
  [];
let session: Session | undefined;
try {
  session = await launch();
  const { mpv, click, key, evaluate } = session;
  const tracks = trackList.parse(await mpv("get_property", "track-list"));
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
  const actual: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(expected)) {
    await until(async () => {
      actual[name] = await mpv("get_property", name);
      if (typeof value === "string" && value.startsWith("#")) {
        const color = String(actual[name]).toUpperCase().replace(/^#/, "");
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
  const invokePlayer = (action: unknown) => evaluate(
    `window.__TAURI_INTERNALS__.invoke("player_action", { action: ${JSON.stringify(action)} })`,
  );
  await invokePlayer({ type: "set_subtitle_margin", value: 36 });
  await invokePlayer({ type: "set_volume", value: 37 });
  await until(async () => (await mpv("get_property", "volume")) === 37, "semantic volume action reaches mpv");
  const nativeView = z.object({
    revision: z.number(), state: z.object({ volume: z.number() }),
    preferences: z.object({ volume: z.number(), remaining: z.boolean() }),
  }).parse(await evaluate('window.__TAURI_INTERNALS__.invoke("player_snapshot")'));
  assert.equal(nativeView.state.volume, 37);
  assert.equal(nativeView.preferences.volume, 37);
  await invokePlayer({ type: "toggle_remaining" });
  const invalidSpeed = await evaluate('window.__TAURI_INTERNALS__.invoke("player_action", {action:{type:"set_speed",value:-1}}).then(() => false, () => true)');
  assert.equal(invalidSpeed, true, "Rust rejects invalid playback speed");
  results.push({ check: "semantic IPC updates native state and rejects invalid actions", status: "PASS" });
  const bounds = popoverBounds.parse(
    await evaluate(
      '(() => { const p=document.querySelector("[data-slot=popover-content]"); const r=p.getBoundingClientRect(); return {width:r.width,height:r.height,scrollHeight:p.scrollHeight,clientHeight:p.clientHeight,overlay:!!document.querySelector("[data-slot=dialog-overlay]")}; })()',
    ),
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
  const preferencesFile = path.join(profile, "native", "preferences.json");
  const saved = await until(async () => {
    const preferences = z.object({ subtitleAppearance: z.looseObject({ size: z.number() }) })
      .parse(JSON.parse(await readFile(preferencesFile, "utf8")));
    return preferences.subtitleAppearance.size === 72 ? JSON.stringify(preferences.subtitleAppearance) : null;
  }, "appearance saved by the Rust player");
  const savedAppearance = z
    .looseObject({ size: z.number() })
    .parse(JSON.parse(saved));
  assert.equal(savedAppearance.size, 72);
  await close(session);
  session = undefined;
  const restarted = await launch();
  session = restarted;
  await until(
    async () => (await restarted.mpv("get_property", "sub-font-size")) === 72,
    "saved size restored after process restart",
  );
  await until(
    async () => (await restarted.mpv("get_property", "sub-pos")) === 70,
    "saved position restored after process restart",
  );
  assert.deepEqual(
    z.object({ subtitleAppearance: z.unknown() }).parse(
      JSON.parse(await readFile(preferencesFile, "utf8")),
    ).subtitleAppearance,
    savedAppearance,
  );
  results.push({
    check: "saved appearance survives a real application restart",
    status: "PASS",
    saved: savedAppearance,
  });
  await restarted.appearance();
  await restarted.click('button[aria-label="Reset to defaults"]');
  await until(
    async () =>
      (await restarted.mpv("get_property", "sub-font-size")) === 42 &&
      (await restarted.mpv("get_property", "sub-pos")) === 100,
    "reset reaches mpv",
  );
  results.push({ check: "reset restores native defaults", status: "PASS" });
  await restarted.screenshot("appearance-compact.png");
  const appearanceViewport = size.parse(await restarted.evaluate('({width: innerWidth, height: innerHeight})'));
  await restarted.evaluate('window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(800, 441))');
  await until(() => restarted.evaluate('Math.abs(innerHeight - 441) <= 1'), "short window for subtitle appearance");
  assert.equal(await restarted.evaluate(`(() => {
    const panel = document.querySelector("#appearance");
    panel.scrollTop = panel.scrollHeight;
    const footer = panel.querySelector("footer").getBoundingClientRect();
    const scrollsToFooter = panel.scrollTop > 0 && footer.bottom <= panel.getBoundingClientRect().bottom;
    panel.scrollTop = 0;
    return scrollsToFooter;
  })()`), true, "Subtitle Appearance must scroll to its footer inside a short window");
  await restarted.evaluate(`window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(${appearanceViewport.width}, ${appearanceViewport.height}))`);
  await until(() => restarted.evaluate(`Math.abs(innerHeight - ${appearanceViewport.height}) <= 1`), "restore window height");
  results.push({ check: "subtitle appearance scrolls within a short window", status: "PASS" });
  await restarted.click('button[aria-label="Close subtitle appearance"]');
  await until(
    () =>
      restarted.evaluate(
        'document.activeElement?.getAttribute("aria-label") === "Subtitles and audio"',
      ),
    "focus restored to subtitles button",
  );
  results.push({
    check: "closing the popover restores keyboard focus",
    status: "PASS",
  });
  const controls = size.extend({
    viewport: z.number(),
    timeline: z.number(),
    centerOffset: z.number(),
    timelineAboveTransport: z.boolean(),
    titleAboveTimeline: z.boolean(),
    topBarText: z.string(),
    topEdgeDraggable: z.boolean(),
  }).parse(
    await restarted.evaluate(
      `(() => {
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
      })()`,
    ),
  );
  assert.ok(controls.width >= Math.min(controls.viewport * 0.9, 1120));
  assert.ok(controls.width <= 1120 && controls.height <= 132);
  assert.ok(Math.abs(controls.timeline - controls.width) <= 1);
  assert.ok(Math.abs(controls.centerOffset) <= 1 && controls.timelineAboveTransport);
  assert.ok(controls.titleAboveTimeline && controls.topEdgeDraggable);
  assert.equal(controls.topBarText, "");
  results.push({
    check: "video title sits above the wide timeline and the top edge remains draggable",
    status: "PASS",
    controls,
  });
  await restarted.screenshot("controls-compact.png");
  await restarted.mpv("sub-add", srt, "select");
  await until(
    async () =>
      trackList
        .parse(await restarted.mpv("get_property", "track-list"))
        .some(
          (track) => track.type === "sub" && track.external && track.selected,
        ),
    "external SRT selected",
  );
  await until(
    async () =>
      String(await restarted.mpv("get_property", "sub-text")).includes(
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
  const pixels = (name: string) => {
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
  const ui = restarted;
  const invoke = (action: unknown) => ui.evaluate(
    `window.__TAURI_INTERNALS__.invoke("player_action", {action:${JSON.stringify(action)}})`,
  );
  await ui.mpv("set_property", "pause", true);
  await ui.key('body', "q", 81);
  await until(() => ui.evaluate('Boolean(document.querySelector("#queue"))'), "queue shortcut");
  const seekPoint = point.parse(await ui.evaluate(`(() => {
    const seek = document.querySelector("#seek-area").getBoundingClientRect();
    return {x: seek.left + seek.width * 0.9, y: seek.top + seek.height / 2};
  })()`));
  await ui.cdp({ method: "Input.dispatchMouseEvent", params: { type: "mouseMoved", ...seekPoint } });
  await until(() => ui.evaluate('Boolean(document.querySelector(".seek-tooltip"))'), "seek tooltip with queue open");
  assert.equal(await ui.evaluate(`(() => {
    const tooltip = document.querySelector(".seek-tooltip");
    const rect = tooltip.getBoundingClientRect();
    const queue = document.querySelector("#queue").getBoundingClientRect();
    const x = rect.left + rect.width / 2;
    const y = rect.top + 4;
    tooltip.style.pointerEvents = "auto";
    const hit = tooltip.contains(document.elementFromPoint(x, y));
    tooltip.style.removeProperty("pointer-events");
    return hit && x > queue.left && x < queue.right && y > queue.top && y < queue.bottom;
  })()`), true, "The seek tooltip must paint above the queue where they overlap");
  results.push({ check: "seek tooltip stays visible with the queue open", status: "PASS" });
  const queueMedia = path.join(output, "queue-second.mkv");
  await (await import("node:fs/promises")).copyFile(media, queueMedia);
  await invoke({ type: "open_paths", paths: [queueMedia], append: true });
  await until(() => ui.evaluate('document.querySelectorAll("#queue li").length === 2'), "native queue rendered");
  await ui.click('#queue .queue-title', "queue-second.mkv");
  await until(async () => (await ui.mpv("get_property", "path")) === queueMedia, "queue selection");
  await ui.click('button[aria-label="Remove embedded-srt.mkv from queue"]');
  await until(() => ui.evaluate('document.querySelectorAll("#queue li").length === 1'), "queue removal");
  await ui.click("#queue .secondary", "Repeat off");
  await until(async () => (await ui.mpv("get_property", "loop-playlist")) === "inf", "queue repeat all");
  await ui.click("#queue .secondary", "Repeat all");
  await until(async () => (await ui.mpv("get_property", "loop-file")) === "inf", "queue repeat one");
  results.push({ check: "queue renders, selects, removes, and cycles repeat through the UI", status: "PASS" });

  await ui.mpv("set_property", "pause", true);
  await ui.mpv("seek", 6, "absolute+exact");
  await ui.key("body", "j", 74);
  await until(async () => Number(await ui.mpv("get_property", "time-pos")) < 1, "seek shortcut");
  await ui.key("body", "9", 57);
  await until(async () => Number(await ui.mpv("get_property", "time-pos")) >= 9.5, "fraction shortcut, allowing keyframe snapping");
  await ui.key("body", "m", 77);
  await until(async () => (await ui.mpv("get_property", "mute")) === true, "mute shortcut");
  await ui.key("body", "m", 77);
  await until(async () => (await ui.mpv("get_property", "mute")) === false, "unmute shortcut");
  await ui.mpv("set_property", "volume", 50);
  await ui.key('[role=slider][aria-label="Volume"]', "ArrowLeft", 37);
  await until(async () => (await ui.mpv("get_property", "volume")) === 49, "native slider keyboard change");
  assert.ok(Number(await ui.mpv("get_property", "time-pos")) >= 9.5, "volume arrows must not trigger seeking");
  await ui.key('[role=slider][aria-label="Seek"]', "Home", 36);
  await until(async () => Number(await ui.mpv("get_property", "time-pos")) < 1, "seek slider commit");
  const wasRemaining = await ui.evaluate('document.querySelector("button[aria-label=\\"Toggle remaining time\\"]").textContent.startsWith("-")');
  await ui.click('button[aria-label="Toggle remaining time"]');
  await until(async () => (await ui.evaluate('document.querySelector("button[aria-label=\\"Toggle remaining time\\"]").textContent.startsWith("-")')) !== wasRemaining, "remaining-time display");
  results.push({ check: "shortcuts and accessible sliders update native playback without key leakage", status: "PASS" });

  await ui.click('button[aria-label="Playback speed"]');
  await ui.key('#menu button', "End", 35);
  await ui.key('#menu button:last-child', "Enter", 13);
  await until(async () => (await ui.mpv("get_property", "speed")) === 2, "keyboard menu selection");
  await ui.key("body", "?", 191);
  await until(() => ui.evaluate('Boolean(document.querySelector("#help[open]"))'), "help dialog");
  const positionBeforeHelp = await ui.mpv("get_property", "time-pos");
  await ui.key("#help button", "j", 74);
  assert.equal(await ui.mpv("get_property", "time-pos"), positionBeforeHelp, "help must suppress playback shortcuts");
  await ui.key("#help button", "Escape", 27);
  await until(() => ui.evaluate('!document.querySelector("#help[open]")'), "help escape");
  results.push({ check: "menus support arrow navigation and help contains keyboard input", status: "PASS" });

  await ui.appearance();
  await ui.evaluate(`window.__reelOriginalInvoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async (...args) => {
      const result = await window.__reelOriginalInvoke(...args);
      if (args[0] === "player_action" && args[1]?.action?.type === "set_subtitle_appearance")
        await new Promise(resolve => setTimeout(resolve, 300));
      return result;
    };`);
  try {
    await ui.key('[role=slider][aria-label="Text size"]', "End", 35);
    await ui.key('[role=slider][aria-label="Outline thickness"]', "End", 35);
    assert.deepEqual(await ui.evaluate(`[...document.querySelectorAll("#appearance input")].slice(0,2).map(e=>Number(e.value))`), [72, 6]);
    await until(async () => (await ui.mpv("get_property", "sub-font-size")) === 72 &&
      (await ui.mpv("get_property", "sub-border-size")) === 6, "rapid draft changes applied");
  } finally {
    await ui.evaluate('window.__TAURI__.core.invoke = window.__reelOriginalInvoke; delete window.__reelOriginalInvoke;');
  }
  await ui.click('button[aria-label="Close subtitle appearance"]');
  results.push({ check: "rapid subtitle edits retain the latest draft while native replies are delayed", status: "PASS" });

  const newestTitle = await ui.evaluate('document.querySelector("#playback-title").textContent');
  await ui.evaluate(`(async () => {
    const current = await window.__TAURI__.core.invoke("player_snapshot");
    const stale = structuredClone(current); stale.revision = 0; stale.state["media-title"] = "stale title";
    await window.__TAURI__.event.emit("player-state", stale);
    await window.__TAURI__.event.emit("player-state", {invalid:true});
  })()`);
  await delay(150);
  assert.equal(await ui.evaluate('document.querySelector("#playback-title").textContent'), newestTitle);
  await ui.evaluate('window.__TAURI__.event.emit("player-notice", "Native verification notice")');
  await until(() => ui.evaluate('document.querySelector("#osd").textContent === "Native verification notice"'), "native notice");
  results.push({ check: "stale and malformed snapshots cannot replace current state and native notices render", status: "PASS" });

  await ui.evaluate('window.__TAURI__.event.emit("tauri://drag-enter", {})');
  await until(() => ui.evaluate('Boolean(document.querySelector("#drop"))'), "native drag indicator");
  await ui.evaluate(`window.__TAURI__.event.emit("tauri://drag-drop", {paths:[${JSON.stringify(media)}],position:{x:1100,y:100}})`);
  await until(async () => trackList.safeParse(await ui.mpv("get_property", "track-list")).success &&
    (await ui.evaluate('document.querySelectorAll("#queue li").length')) === 2, "drop onto queue appends");
  await ui.evaluate('window.__TAURI__.event.emit("tauri://drag-drop", {invalid:true})');
  await delay(150);
  assert.equal(await ui.evaluate('document.querySelectorAll("#queue li").length'), 2);
  results.push({ check: "Tauri drop events append onto the queue and malformed payloads are ignored", status: "PASS" });

  await ui.key("body", "f", 70);
  await until(() => ui.evaluate('document.querySelector("#app").dataset.fullscreen === "true"'), "fullscreen entry");
  assert.equal(await ui.evaluate('window.__TAURI__.window.getCurrentWindow().isFullscreen()'), true);
  await ui.click("#cinema-toggle");
  await until(() => ui.evaluate('document.querySelector("#cinema-toggle").ariaPressed === "true"'), "cinema mode in fullscreen");
  await ui.key("#cinema-toggle", "Escape", 27);
  await until(() => ui.evaluate('document.querySelector("#cinema-toggle").ariaPressed === "false"'), "Escape unlocks cinema mode");
  assert.equal(await ui.evaluate('window.__TAURI__.window.getCurrentWindow().isFullscreen()'), true);
  await ui.key("body", "Escape", 27);
  await until(() => ui.evaluate('document.querySelector("#app").dataset.fullscreen === "false"'), "fullscreen exit");
  await ui.key("body", "t", 84);
  await until(() => ui.evaluate('window.__TAURI__.window.getCurrentWindow().isAlwaysOnTop()'), "pin entry");
  await ui.key("body", "t", 84);
  await until(async () => !(await ui.evaluate('window.__TAURI__.window.getCurrentWindow().isAlwaysOnTop()')), "pin exit");
  results.push({ check: "fullscreen and pin shortcuts change the actual native window", status: "PASS" });

  await ui.evaluate(`window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(440,280))`);
  await delay(250);
  const compact = await ui.evaluate(`(() => {
    const controls = document.querySelector("#controls").getBoundingClientRect();
    const transport = document.querySelector(".transport-controls").getBoundingClientRect();
    const viewing = document.querySelector(".right-controls").getBoundingClientRect();
    return {width:innerWidth,height:innerHeight,controls:controls.toJSON(),
      viewingClearsTransport: viewing.left >= transport.right,
      buttons:[...document.querySelectorAll("#controls button")].filter(e=>getComputedStyle(e).display !== "none").map(e=>e.getBoundingClientRect().toJSON())};
  })()`);
  const compactSchema = z.object({width:z.number(),height:z.number(),controls:z.object({left:z.number(),right:z.number(),bottom:z.number()}),
    viewingClearsTransport: z.boolean(),
    buttons:z.array(z.object({left:z.number(),right:z.number()}))});
  const small = compactSchema.parse(compact);
  assert.ok(small.controls.left >= 0 && small.controls.right <= small.width && small.controls.bottom <= small.height);
  assert.ok(small.buttons.every(b => b.left >= 0 && b.right <= small.width));
  assert.ok(small.viewingClearsTransport);
  await ui.screenshot("controls-small.png");
  await until(() => ui.evaluate('document.querySelector("#osd").textContent === ""'), "transient notice clears");
  const cinema = await readFile(path.join(root, "scripts/check-cinema.js"), "utf8");
  const cinemaChecks = z.object({ passed: z.number().int().positive(), failed: z.literal(0) }).parse(await ui.evaluate(cinema));
  results.push({ check: "Cinema mode is beside Full screen and stays reachable while locked", status: "PASS", ...cinemaChecks });
  await ui.evaluate('window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(1120,660))');
  await ui.evaluate('document.activeElement?.blur()');
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:100,y:200}});
  await ui.mpv("set_property", "pause", false);
  await until(() => ui.evaluate('document.querySelector("#app").dataset.chrome === "hidden"'), "playback chrome auto-hide");
  assert.equal(await ui.evaluate('getComputedStyle(document.querySelector("#playback-title")).visibility'), "hidden");
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:120,y:220}});
  await until(() => ui.evaluate('document.querySelector("#app").dataset.chrome === "shown"'), "pointer wakes chrome");
  results.push({ check: "controls fit the minimum window and auto-hide wakes on pointer movement", status: "PASS" });

  assert.equal(await ui.evaluate('document.querySelector("#center-play") === null'), true);
  await ui.click('button[aria-label="Pause"]');
  await until(() => ui.evaluate('Boolean(document.querySelector("#center-play button[aria-label=Play]"))'), "pause reveals center play button");
  await ui.click("#center-play button");
  await until(async () => (await ui.mpv("get_property", "pause")) === false, "center play button resumes playback");
  results.push({ check: "playing video leaves the center clear and pausing reveals a play button", status: "PASS" });

  await ui.mpv("set_property", "pause", true);
  await ui.evaluate(`(async () => {
    const view = await window.__TAURI__.core.invoke("player_snapshot");
    view.revision += 100;
    view.state["track-list"].push(
      {id:91,type:"sub",lang:"th"},
      {id:92,type:"sub",lang:"not_a_language"},
      {id:93,type:"sub",title:"<img src=x onerror=alert(1)>"},
    );
    await window.__TAURI__.event.emit("player-state", view);
  })()`);
  await ui.click('button[aria-label="Subtitles and audio"]');
  await until(() => ui.evaluate('document.querySelector("#menu").textContent.includes("Thai")'), "localized track name");
  assert.equal(await ui.evaluate('document.querySelector("#menu").textContent.includes("not_a_language")'), true);
  assert.equal(await ui.evaluate('document.querySelector("#menu img") === null && document.querySelector("#menu").textContent.includes("<img src=x onerror=alert(1)>")'), true);
  results.push({ check: "track labels use platform language names, handle invalid codes, and escape markup", status: "PASS" });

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
