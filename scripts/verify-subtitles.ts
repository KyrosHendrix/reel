import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { copyFile, mkdir, mkdtemp, readdir, readFile, unlink, writeFile } from "node:fs/promises";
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
const verifyPlayerFeatures = process.argv.includes("--player-features");
const output = path.join(root, verifyPlayerFeatures ? "src-tauri/target/player-feature-proof" : "src-tauri/target/subtitle-proof");
await mkdir(output, { recursive: true });
const profile = await mkdtemp(path.join(output, "profile-"));
const nativeConfig = path.join(profile, "native");
const mpvConfig = path.join(nativeConfig, "mpv");
await mkdir(mpvConfig, { recursive: true });
await writeFile(path.join(mpvConfig, "mpv.conf"), "ao=null\n");
const executable = path.resolve(
  process.argv[2] ?? path.join(root, "src-tauri/target/debug/reel.exe"),
);
const media = path.join(verifyPlayerFeatures ? profile : output, "embedded-srt.mkv");
const srt = path.join(verifyPlayerFeatures ? profile : output, "sample.srt");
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
    verifyPlayerFeatures ? "testsrc2=s=320x180:r=10:d=130" : "color=c=0x18344e:s=1280x720:r=25:d=12",
    "-i",
    srt,
    ...(verifyPlayerFeatures ? ["-f", "lavfi", "-i", "anullsrc=r=48000:cl=mono:d=130", "-map", "2:a", "-c:a", "aac"] : []),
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

async function launch(paths = [media], expected = paths[0]) {
  const server = net.createServer();
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const port = address.port;
  await new Promise((resolve) => server.close(resolve));
  const app = spawn(executable, paths, {
    cwd: path.dirname(executable),
    windowsHide: true,
    stdio: "ignore",
    env: {
      ...process.env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      WEBVIEW2_USER_DATA_FOLDER: profile,
      APPDATA: path.join(profile, "roaming"),
      REEL_CONFIG_DIR: nativeConfig,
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
      async () => (await mpv("get_property", "path")) === expected &&
        Number(await mpv("get_property", "duration")) > 0,
      "mpv loads the expected media",
    );
    if (!verifyPlayerFeatures) {
      await mpv("set_property", "pause", true);
      await mpv("seek", 1, "absolute+exact");
      await until(
        async () =>
          String(await mpv("get_property", "sub-text")).includes(
            "Reel subtitle appearance",
          ),
        "embedded SRT rendering",
      );
    }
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
    async function key(selector: string, key: string, code: number) {
      for (const type of ["keyDown", "keyUp"]) {
        await cdp({ method: "Input.dispatchKeyEvent", params: { type, key: "Tab", windowsVirtualKeyCode: 9 } });
      }
      await evaluate(
        `document.activeElement?.blur(); document.querySelector(${JSON.stringify(selector)}).focus()`,
      );
      for (const type of ["keyDown", "keyUp"]) {
        await cdp({
          method: "Input.dispatchKeyEvent",
          params: { type, key, windowsVirtualKeyCode: code, ...(key === "Enter" && type === "keyDown" ? {text: "\r"} : {}) },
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

async function close(session: Session) {
  session.pipe.destroy();
  try {
    await session.evaluate(
      'document.querySelector("button[aria-label=Close]").click()',
    );
  } catch {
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

function submitSaveDialog(appPid: Session["app"]["pid"], target: string) {
  assert.ok(appPid);
  const script = `
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    Add-Type @'
    using System;
    using System.Runtime.InteropServices;
    using System.Text;

    public static class ReelSaveDialog {
        private const uint WM_SETTEXT = 0x000C;
        private const uint WM_GETTEXT = 0x000D;
        private const uint WM_COMMAND = 0x0111;
        private const int IDOK = 1;
        private delegate bool WindowCallback(IntPtr window, IntPtr data);
        [DllImport("user32.dll")]
        private static extern bool EnumChildWindows(IntPtr parent, WindowCallback callback, IntPtr data);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetClassName(IntPtr window, StringBuilder name, int length);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr size, StringBuilder text);
        [DllImport("user32.dll")]
        private static extern IntPtr GetParent(IntPtr window);
        [DllImport("user32.dll")]
        private static extern int GetDlgCtrlID(IntPtr window);
        [DllImport("user32.dll")]
        private static extern bool PostMessage(IntPtr window, uint message, IntPtr parameter, IntPtr sender);

        public static bool SaveAs(IntPtr dialog, string filename) {
            IntPtr edit = IntPtr.Zero;
            IntPtr save = IntPtr.Zero;
            EnumChildWindows(dialog, (window, unused) => {
                var name = new StringBuilder(256);
                GetClassName(window, name, name.Capacity);
                if (name.ToString() == "Button" && GetDlgCtrlID(window) == IDOK) {
                    save = window;
                } else if (name.ToString() == "Edit") {
                    var current = new StringBuilder(512);
                    SendMessage(window, WM_GETTEXT, (IntPtr)current.Capacity, current);
                    string value = current.ToString();
                    if (value == "queue" || value == "playlist" ||
                        value == "queue.m3u8" || value == "playlist.m3u8") edit = window;
                }
                return edit == IntPtr.Zero || save == IntPtr.Zero;
            }, IntPtr.Zero);
            return edit != IntPtr.Zero && save != IntPtr.Zero &&
                SendMessage(edit, WM_SETTEXT, IntPtr.Zero, new StringBuilder(filename)) != IntPtr.Zero &&
                PostMessage(GetParent(save), WM_COMMAND, (IntPtr)IDOK, save);
        }
    }
'@
    $element = [Windows.Automation.AutomationElement]
    $id = [int]$env:REEL_VERIFY_DIALOG_PID
    $process = [Windows.Automation.PropertyCondition]::new($element::ProcessIdProperty, $id)
    $title = [Windows.Automation.PropertyCondition]::new($element::NameProperty, 'Export playlist')
    $matching = [Windows.Automation.AndCondition]::new($process, $title)
    $root = $element::RootElement
    $children = [Windows.Automation.TreeScope]::Children
    $descendants = [Windows.Automation.TreeScope]::Descendants
    $deadline = [DateTime]::UtcNow.AddSeconds(8)
    do {
      $dialog = $root.FindFirst($children, $matching)
      if ($dialog) { break }
      foreach ($owner in $root.FindAll($children, $process)) {
        $dialog = $owner.FindFirst($descendants, $matching)
        if ($dialog) { break }
      }
      if ($dialog) { break }
      Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    if (!$dialog) { throw 'Reel export dialog was not found' }
    if (![ReelSaveDialog]::SaveAs([IntPtr]$dialog.Current.NativeWindowHandle, $env:REEL_VERIFY_DIALOG_TARGET)) {
      throw 'Save dialog filename or Save button was not found'
    }
  `;
  const response = spawnSync("powershell.exe", [
    "-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64"),
  ], {
    env: { ...process.env, REEL_VERIFY_DIALOG_PID: String(appPid), REEL_VERIFY_DIALOG_TARGET: target },
    encoding: "utf8",
    timeout: 15000,
    windowsHide: true,
  });
  assert.equal(response.status, 0, `${response.error ?? ""} ${response.stderr}`);
}

async function verifyFeatures() {
  const second = path.join(profile, "second 媒体.mkv");
  const missing = path.join(profile, "removed.mkv");
  await copyFile(media, second);
  await copyFile(media, missing);
  const pass = (check: string, detail = {}) => {
    results.push({ check, status: "PASS", ...detail });
    console.log(`PASS: ${check}`);
  };
  const trackMenu = 'button[aria-label="Subtitles and audio"]';
  const videoMenu = 'button[aria-label="Video adjustments"]';
  const queueButton = 'button[aria-label="Queue"]';
  const entries = z.array(z.object({ filename: z.string(), id: z.number(), current: z.boolean().optional() }));
  const dimensions = z.object({
    w: z.number(), h: z.number(), ml: z.number(), mr: z.number(), mt: z.number(), mb: z.number(),
  });
  let ui = await launch();
  try {
    const { mpv, click, key, evaluate } = ui;
    const property = async (name: string, expected: unknown) => {
      await until(async () => (await mpv("get_property", name)) === expected, `${name} = ${expected}`);
    };
    await property("current-ao", "null");
    pass("Native UI checks use no speaker output");
    await click(trackMenu);
    const offset = (label: string, value: string) => until(
      () => evaluate(`document.querySelector('output[aria-label="${label}"]')?.textContent === ${JSON.stringify(value)}`),
      `${label} reads ${value}`,
    );
    await click('button[aria-label="Decrease Audio delay by 100 ms"]');
    await offset("Audio delay", "-0.100s");
    await property("audio-delay", -0.1);
    await click('button[aria-label="Increase Audio delay by 100 ms"]');
    await click('button[aria-label="Increase Audio delay by 100 ms"]');
    await offset("Audio delay", "+0.100s");
    await click('button[aria-label="Reset Audio delay"]');
    await offset("Audio delay", "+0.000s");
    await property("audio-delay", 0);
    await key("#menu button", "z", 90);
    await offset("Subtitle delay", "-0.100s");
    await key("#menu button", "x", 88);
    await offset("Subtitle delay", "+0.000s");
    await click('button[aria-label="Decrease Subtitle delay by 100 ms"]');
    await property("sub-delay", -0.1);
    await click('button[aria-label="Increase Subtitle delay by 100 ms"]');
    await click('button[aria-label="Increase Subtitle delay by 100 ms"]');
    await offset("Subtitle delay", "+0.100s");
    await click('button[aria-label="Reset Subtitle delay"]');
    await property("sub-delay", 0);
    await click('#menu button[role="menuitemradio"]', "Off");
    await until(async () => trackList.parse(await mpv("get_property", "track-list")).every((track) => track.type !== "sub" || !track.selected), "subtitles off");
    await click(trackMenu);
    await click('#menu button[role="menuitemradio"]', "Embedded SRT");
    await property("sid", 1);
    pass("Delay buttons, signed readouts, Z/X and subtitle track selection use live mpv state");

    await evaluate('window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(440,280))');
    await until(() => evaluate('innerWidth === 440 && innerHeight === 280'), "minimum player size");
    const queueView = "#queue-view-toggle";
    const playlistName = 'input[aria-label="Playlist name"]';
    const focused = (selector: string) =>
      evaluate(`document.activeElement.matches(${JSON.stringify(selector)})`);
    await mpv("loadfile", second, "append");
    await click(queueButton);
    await until(() => evaluate('document.querySelectorAll("#queue li").length === 2'), "compact queue entries");
    assert.equal(await focused(queueView), true);
    assert.equal(await evaluate('(() => { const list = document.querySelector("#queue .queue-scroll"); list.scrollTop = list.scrollHeight; return list.scrollTop > 0; })()'), true);
    await key(queueView, "Enter", 13);
    await until(() => evaluate('document.querySelector("#queue h2")?.textContent === "Playlists"'), "Playlists opens");
    assert.equal(await focused(queueView), true);
    assert.equal(await evaluate('document.querySelector("#queue .queue-scroll").scrollTop'), 0);
    await ui.cdp({ method: "Input.dispatchKeyEvent", params: { type: "keyDown", key: "Tab", windowsVirtualKeyCode: 9 } });
    await ui.cdp({ method: "Input.dispatchKeyEvent", params: { type: "keyUp", key: "Tab", windowsVirtualKeyCode: 9 } });
    assert.equal(await focused(playlistName), true);
    await key(playlistName, "Escape", 27);
    assert.equal(await evaluate('document.querySelector("#queue h2")?.textContent'), "Queue");
    assert.equal(await focused(queueView), true);
    await click(queueView);
    await click(queueView);
    assert.equal(await focused(queueView), true);
    await key(queueView, "Escape", 27);
    assert.equal(await evaluate('document.querySelector("#queue")'), null);
    assert.equal(await focused(queueButton), true);
    await mpv("playlist-remove", 1);
    pass("At 440 by 280, Playlists opens by keyboard, tabs to the name field, and restores focus on Back and Escape");

    const geometry = async () => dimensions.parse(await mpv("get_property", "osd-dimensions"));
    const fits = async () => {
      const rect = await geometry();
      return rect.mt > 5 && rect.mb > 5 && rect;
    };
    const fit = await until(fits, "embedded Fit letterboxing at 440 by 280");
    assert.ok(Number(await mpv("get_property", "wid")) > 0);
    await click(videoMenu);
    await click('#menu button', "Fill");
    await property("panscan", 1);
    const fill = await until(async () => {
      const rect = await geometry();
      return Math.abs(rect.mt) <= 1 && rect.ml < -10 && rect;
    }, "embedded Fill crops the sides");
    await click('#menu button', "Fit");
    await until(fits, "embedded Fit restored");
    for (const [label, ratio] of [["1:1", 1], ["4:3", 4 / 3], ["16:9", 16 / 9], ["21:9", 21 / 9]] as const) {
      await click('#menu button', label);
      await until(async () => {
        const rect = await geometry();
        return Math.abs((rect.w - rect.ml - rect.mr) / (rect.h - rect.mt - rect.mb) - ratio) < 0.025;
      }, `${label} rendered aspect ratio`);
      assert.equal(await evaluate(`[...document.querySelectorAll('#menu button')].find(e => e.textContent === "${label}").getAttribute('aria-checked')`), "true");
    }
    await click('#menu button', "Original");
    await until(fits, "original aspect restored");
    await click('#menu button', "Rotate 90°");
    await property("video-rotate", 90);
    const rotated = await until(async () => {
      const rect = await geometry();
      return rect.ml > 100 && rect.mr > 100 && rect;
    }, "embedded rotated geometry");
    await click('button[aria-label="Reset rotation"]');
    await property("video-rotate", 0);
    await until(fits, "embedded rotation reset");
    await click("#cinema-toggle");
    assert.equal(await evaluate('document.querySelector("#menu") === null && document.querySelector(\'button[aria-label="Video adjustments"]\').matches(":disabled")'), true);
    await key("#cinema-toggle", "x", 88);
    await property("sub-delay", 0);
    await key("#cinema-toggle", "Escape", 27);
    await click('button[aria-label="Full screen"]');
    await until(() => evaluate('document.querySelector("#app").dataset.fullscreen === "true"'), "fullscreen enters");
    await click('button[aria-label="Exit full screen"]');
    await until(() => evaluate('document.querySelector("#app").dataset.fullscreen === "false"'), "fullscreen exits");
    await key('[role=slider][aria-label="Seek"]', "Home", 36);
    await until(async () => Number(await mpv("get_property", "time-pos")) < 4, "seek after video adjustments");
    pass("Fit, Fill, aspect, and rotation change embedded mpv geometry at minimum size with Cinema, fullscreen, and seek", { fit, fill, rotated });

    await evaluate('window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(900,520))');
    await until(() => evaluate('innerWidth === 900'), "room for all queue rows");
    const open = (...paths: string[]) => evaluate(`window.__TAURI__.core.invoke("player_action", {action:${JSON.stringify({ type: "open_paths", paths, append: true })}})`);
    const playlist = async () => entries.parse(await mpv("get_property", "playlist"));
    await open(missing, second, media);
    await click(queueButton);
    await until(() => evaluate('document.querySelectorAll("#queue li").length === 4'), "queue entries in WebView2");
    const original = await playlist();
    const active = original[3];
    await evaluate('document.querySelector("#queue li:last-child .queue-title").scrollIntoView({block:"nearest"})');
    await click('#queue li:last-child .queue-title');
    await until(async () => (await playlist())[3].current, "select the second copy of the same path");
    await mpv("seek", 25, "absolute+exact");
    await mpv("set_property", "audio-delay", -0.225);
    await mpv("set_property", "sub-delay", 0.35);
    await click('#queue li:last-child button[aria-label$=" up"]');
    await until(async () => (await playlist())[2].id === active.id, "move active duplicate up");
    await key('#queue li:nth-child(3) button[aria-label$=" down"]', "Enter", 13);
    await until(async () => (await playlist())[3].id === active.id, "move active duplicate back to end");
    await until(() => evaluate('document.activeElement === document.querySelector("#queue li:last-child .queue-title")'), "keyboard focus follows an item moved to the queue boundary");
    await click('#queue li:nth-child(3) button[aria-label$=" up"]');
    const reordered = await playlist();
    assert.deepEqual(reordered.map((entry) => entry.id), [original[0].id, original[2].id, original[1].id, active.id]);
    assert.equal(reordered[3].current, true);
    assert.ok(Number(await mpv("get_property", "time-pos")) >= 25);
    await property("pause", false);
    await click("#cinema-toggle");
    assert.equal(await evaluate('document.querySelector("#queue") === null'), true);
    await key("#cinema-toggle", "Escape", 27);
    await close(ui);
    assert.ok((await readdir(path.join(profile, "native", "mpv", "watch_later"))).length > 0);
    const persistedQueue = path.join(profile, "native", "queue.json");
    const beforeOffline = await readFile(persistedQueue, "utf8");
    await unlink(missing);
    ui = await launch([], media);
    const restored = entries.parse(await ui.mpv("get_property", "playlist"));
    assert.deepEqual(restored.map((entry) => entry.filename), [media, second, media]);
    assert.equal(restored[2].current, true);
    assert.ok(Number(await ui.mpv("get_property", "time-pos")) >= 25);
    await ui.click(trackMenu);
    await until(() => ui.evaluate('document.querySelector(\'output[aria-label="Audio delay"]\')?.textContent === "-0.225s" && document.querySelector(\'output[aria-label="Subtitle delay"]\')?.textContent === "+0.350s"'), "watch-later delays visible on restart");
    assert.equal(await readFile(persistedQueue, "utf8"), beforeOffline, "opening a filtered queue must preserve its saved paths");
    pass("Reorder preserves the active duplicate, position, and keyboard focus; launch skips offline paths and shows resumed delays");

    await ui.key("#menu button", "Escape", 27);
    await ui.click(queueButton);
    await ui.click('button[aria-label="Export queue"]');
    const currentExport = path.join(profile, "queue.m3u8");
    submitSaveDialog(ui.app.pid, currentExport);
    const expectedM3u8 = "#EXTM3U\n./embedded-srt.mkv\n./second 媒体.mkv\n./embedded-srt.mkv\n";
    assert.equal(await until(() => readFile(currentExport, "utf8"), "queue M3U8 saved by the dialog"), expectedM3u8);
    await ui.click("#queue header button", "Playlists");
    await ui.click('input[aria-label="Playlist name"]');
    await ui.cdp({ method: "Input.insertText", params: { text: "Night session" } });
    await ui.click("#queue button", "Save queue");
    await until(() => ui.evaluate('Boolean(document.querySelector(\'button[title="Open Night session"]\'))'), "named playlist saved");
    await close(ui);
    ui = await launch([second]);
    assert.deepEqual(entries.parse(await ui.mpv("get_property", "playlist")).map((entry) => entry.filename), [second]);
    pass("Explicit media launch takes precedence over the saved queue");
    await ui.click(queueButton);
    await ui.click("#queue header button", "Playlists");
    await ui.click('button[aria-label="Export Night session"]');
    const savedExport = path.join(profile, "saved.m3u8");
    submitSaveDialog(ui.app.pid, savedExport);
    assert.equal(await until(() => readFile(savedExport, "utf8"), "named M3U8 saved by the dialog"), expectedM3u8);
    await ui.click('button[title="Open Night session"]');
    await until(async () => {
      const items = entries.parse(await ui.mpv("get_property", "playlist"));
      return items.length === 3 && items[2].current;
    }, "named playlist replaces the current queue and restores the active duplicate");
    assert.deepEqual(entries.parse(await ui.mpv("get_property", "playlist")).map((entry) => entry.filename), [media, second, media]);
    await ui.click("#queue header button", "Playlists");
    const playlistsPath = path.join(profile, "native", "playlists.json");
    const savedPlaylists = await readFile(playlistsPath, "utf8");
    await ui.click('button[aria-label="Remove playlist Night session"]');
    await until(() => ui.evaluate('!document.querySelector(\'button[title="Open Night session"]\')'), "playlist removed");
    assert.deepEqual(JSON.parse(await readFile(playlistsPath, "utf8")), {});
    assert.equal(entries.parse(await ui.mpv("get_property", "playlist"))[2].current, true);
    await ui.mpv("loadlist", savedExport, "replace");
    const reimported = entries.parse(await ui.mpv("get_property", "playlist"));
    assert.deepEqual(reimported.map((entry) => path.resolve(entry.filename)), [media, second, media]);
    pass("Named playlists survive restart, reopen and remove; both native exports preserve UTF-8, order and duplicates and mpv can reopen the M3U8");

    await ui.click("#queue-view-toggle");
    await writeFile(playlistsPath, savedPlaylists);
    await ui.click("#queue-view-toggle");
    await until(() => ui.evaluate('Boolean(document.querySelector(\'button[title="Open Night session"]\'))'), "reopened Playlists shows names saved on disk while Reel was open");
    pass("Opening Playlists refreshes names from disk");

    await close(ui);
    const offline = path.join(profile, "offline.mkv");
    const folder = path.join(profile, "fallback");
    const child = path.join(folder, "clip.mkv");
    await mkdir(folder);
    await copyFile(media, child);
    const savedPaths = JSON.stringify({ paths: [offline, folder], active: 0 });
    const replaceWith = (file: string) => ui.evaluate(`window.__TAURI__.core.invoke("player_action", {action:${JSON.stringify({ type: "open_paths", paths: [file], append: false })}})`);
    await writeFile(persistedQueue, savedPaths);
    ui = await launch([], child);
    const corrupt = path.join(profile, "bad.mkv");
    await writeFile(corrupt, "not a video");
    await replaceWith(corrupt);
    await until(() => ui.evaluate('document.querySelector("#osd").textContent.includes("This file cannot be played")'), "corrupt replacement rejected");
    await close(ui);
    assert.equal(await readFile(persistedQueue, "utf8"), savedPaths, "folder expansion and a failed replacement must preserve the offline item");
    await copyFile(media, offline);
    ui = await launch([], offline);
    pass("Folder fallback and a corrupt replacement preserve the active file for the next launch");

    await close(ui);
    await unlink(offline);
    ui = await launch([], child);
    const replacementFolder = path.join(profile, "replacement");
    const replacement = path.join(replacementFolder, "good.mkv");
    await mkdir(replacementFolder);
    await copyFile(media, replacement);
    await replaceWith(replacementFolder);
    await until(async () => await ui.mpv("get_property", "path") === replacement, "valid replacement folder plays");
    await until(async () => (await readFile(persistedQueue, "utf8")).includes("good.mkv"), "successful replacement saved");
    assert.deepEqual(JSON.parse(await readFile(persistedQueue, "utf8")), { paths: [replacement], active: 0 });
    pass("A confirmed replacement from an expanded folder can update the protected queue");

    await writeFile(path.join(output, "results.json"), JSON.stringify({ executable, profile, results }, null, 2));
  } catch (error) {
    if (ui.app.exitCode === null) await ui.screenshot("failure.png").catch(() => {});
    throw error;
  } finally {
    if (ui.app.exitCode === null) await close(ui);
  }
}

if (verifyPlayerFeatures) {
  await verifyFeatures();
} else try {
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
  const usesDefaultFont = async (get: typeof mpv) =>
    (await get("get_property", "sub-font")) === "Arial" &&
    (await get("get_property", "sub-bold")) === true &&
    (await get("get_property", "sub-italic")) === false;
  const usesSoftShadow = async (get: typeof mpv) =>
    (await get("get_property", "sub-border-color")) === "#00000000" &&
    Number(await get("get_property", "sub-shadow-offset")) > 0 &&
    Number(await get("get_property", "sub-blur")) > 0;
  await until(
    async () => (await usesDefaultFont(mpv)) && (await usesSoftShadow(mpv)) && (await mpv("get_property", "sub-font-size")) === 42,
    "default Arial Bold renders embedded SRT with a soft shadow",
  );
  await session.appearance();
  assert.equal(await evaluate('document.querySelector("#subtitle-font-value")?.textContent'), "Arial Bold");
  results.push({ check: "Arial Bold with a soft shadow is the default in Reel and mpv", status: "PASS" });
  const outlineSlider = '[role=slider][aria-label="Outline thickness"]';
  for (let step = 0; step < 4; step++) await key(outlineSlider, "ArrowRight", 39);
  await until(
    async () => (await mpv("get_property", "sub-border-size")) === 2 &&
      (await mpv("get_property", "sub-shadow-offset")) === 0,
    "hard outline for the comparison",
  );
  await mpv("screenshot-to-file", path.join(output, "hard-outline.png"), "subtitles");
  await key(outlineSlider, "Home", 36);
  await until(() => usesSoftShadow(mpv), "soft shadow restored for the comparison");
  await mpv("screenshot-to-file", path.join(output, "before.png"), "subtitles");
  await session.screenshot("popover-open.png");
  await click(
    'button[aria-labelledby="subtitle-font-label subtitle-font-value"]',
  );
  await session.screenshot("font-open.png");
  assert.deepEqual(
    await evaluate('Array.from(document.querySelectorAll("#font-menu button"), button => button.textContent)'),
    ["Arial Bold", "Segoe UI Semibold", "Arial"],
  );
  await click('[role="menuitemradio"]', "Segoe UI Semibold");
  await key('[role=slider][aria-label="Text size"]', "End", 35);
  await key(outlineSlider, "End", 35);
  await key('[role=slider][aria-label="Vertical position"]', "Home", 36);
  for (let i = 0; i < 7; i++)
    await key('[role=slider][aria-label="Vertical position"]', "PageUp", 33);
  await click('button[aria-label="Text color: Yellow"]');
  await click('button[aria-label="Outline color: Black"]');
  const expected = {
    "sub-font": "Segoe UI Semibold",
    "sub-bold": false,
    "sub-font-size": 72,
    "sub-shadow-offset": 0,
    "sub-blur": 0,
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
      "all appearance settings reach the native mpv process through UI interaction",
    status: "PASS",
    actual,
  });
  const invokePlayer = (action: unknown) => evaluate(
    `window.__TAURI_INTERNALS__.invoke("player_action", { action: ${JSON.stringify(action)} })`,
  );
  await invokePlayer({ type: "set_subtitle_margin", value: 51 });
  assert.equal(await mpv("get_property", "sub-margin-y"), 51);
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
  await close(session);
  session = undefined;
  const restarted = await launch();
  session = restarted;
  await until(
    async () =>
      (await restarted.mpv("get_property", "sub-font")) === "Segoe UI Semibold" &&
      (await restarted.mpv("get_property", "sub-font-size")) === 72,
    "saved font and size restored after process restart",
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
      (await usesDefaultFont(restarted.mpv)) &&
      (await usesSoftShadow(restarted.mpv)) &&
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
  await restarted.evaluate('window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(1600,660))');
  await until(() => restarted.evaluate("Math.abs(innerWidth - 1600) <= 1"), "wide player window");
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
  assert.ok(controls.width >= controls.viewport * 0.9);
  assert.ok(controls.height <= 132);
  assert.ok(Math.abs(controls.timeline - controls.width) <= 1);
  assert.ok(Math.abs(controls.centerOffset) <= 1 && controls.timelineAboveTransport);
  assert.ok(controls.titleAboveTimeline && controls.topEdgeDraggable);
  assert.equal(controls.topBarText, "");
  results.push({
    check: "video title sits above the wide timeline and the top edge remains draggable",
    status: "PASS",
    controls,
  });
  await restarted.evaluate(`window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(${appearanceViewport.width}, ${appearanceViewport.height}))`);
  await until(() => restarted.evaluate(`Math.abs(innerWidth - ${appearanceViewport.width}) <= 1`), "restore window width");
  await restarted.screenshot("controls-compact.png");
  await restarted.evaluate(`window.__TAURI__.core.invoke("player_action", {action:{type:"open_paths",paths:[${JSON.stringify(srt)}],append:false}})`);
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
  assert.ok(await usesDefaultFont(restarted.mpv));
  assert.ok(await usesSoftShadow(restarted.mpv));
  results.push({
    check: "standalone SRT loads and renders with Arial Bold and a soft shadow",
    status: "PASS",
  });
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
    const [backgroundR, backgroundG, backgroundB] = decoded.stdout;
    let count = 0, nearBlack = 0, darkened = 0, white = 0,
      top = 720,
      bottom = 0;
    for (let i = 0; i < decoded.stdout.length; i += 3) {
      const [r, g, b] = decoded.stdout.subarray(i, i + 3);
      if (Math.max(r, g, b) <= 5) nearBlack++;
      if (r < backgroundR && g < backgroundG && b < backgroundB) darkened++;
      if (Math.min(r, g, b) >= 245) white++;
      if (r > 160 && g > 140 && (name === "after.png" ? b < 140 : b > 140)) {
        count++;
        const y = Math.floor(i / 3 / 1280);
        top = Math.min(top, y);
        bottom = Math.max(bottom, y);
      }
    }
    return { count, top, bottom, height: bottom - top + 1, nearBlack, darkened, white };
  };
  const before = pixels("before.png"),
    hardOutline = pixels("hard-outline.png"),
    after = pixels("after.png");
  assert.ok(hardOutline.nearBlack > 100 && before.nearBlack === 0, "the default shadow removes the nearly black stroke");
  assert.ok(before.darkened > 100, "the shadow still darkens pixels around the text");
  assert.ok(before.white >= hardOutline.white * 0.95, "the white glyphs stay sharp");
  results.push({
    check: "the same frame shows a shadow without a hard stroke or blurred white glyphs",
    status: "PASS",
    hardOutline,
    softShadow: before,
  });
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
  const original = size.parse(await ui.evaluate('({width: innerWidth, height: innerHeight})'));
  const resize = (width: number, height: number) => ui.evaluate(`window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.dpi.LogicalSize(${width}, ${height}))`);
  const previousMargin = Number(await ui.mpv("get_property", "sub-margin-y"));
  await resize(900, 410);
  await until(async () => {
    if (!await ui.evaluate('Math.abs(innerHeight - 410) <= 1')) return false;
    const margin = Number(await ui.mpv("get_property", "sub-margin-y"));
    const controls = Number(await ui.evaluate('document.querySelector("#controls").getBoundingClientRect().height'));
    return margin > previousMargin && margin / 720 * 410 >= controls;
  }, "paused resize increases subtitle clearance above the controls");
  results.push({ check: "paused resize updates native subtitle clearance", status: "PASS" });
  await resize(original.width, original.height);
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
  await ui.click('#queue .queue-title', "queue-second");
  await until(async () => (await ui.mpv("get_property", "path")) === queueMedia, "queue selection");
  await ui.click('button[aria-label="Remove embedded-srt from queue"]');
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
  await until(() => ui.evaluate('document.querySelector(\'[role=slider][aria-label="Volume"]\').value === "50"'), "volume observation reaches the slider before keyboard input");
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
  const dropAtQueue = (below = false) => ui.evaluate(`(() => {
    const r = document.querySelector("#queue").getBoundingClientRect();
    const position = {x: Math.round((r.left + 10) * devicePixelRatio),
      y: Math.round((${below} ? r.bottom + 6 : r.top + 10) * devicePixelRatio)};
    return window.__TAURI__.event.emit("tauri://drag-drop", {paths:[${JSON.stringify(media)}], position});
  })()`);
  await dropAtQueue();
  await until(() => ui.evaluate('document.querySelectorAll("#queue li").length === 2'), "drop onto queue appends");
  await ui.evaluate('window.__TAURI__.event.emit("tauri://drag-drop", {invalid:true})');
  await delay(150);
  assert.equal(await ui.evaluate('document.querySelectorAll("#queue li").length'), 2);
  await dropAtQueue(true);
  await until(async () => await ui.mpv("get_property", "playlist-count") === 1, "drop below queue replaces");
  results.push({ check: "Inside drops append, outside drops replace, and malformed drops are ignored", status: "PASS" });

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
  await until(() => ui.evaluate(`(() => {
    const title = document.querySelector("#playback-title");
    return document.querySelector("#app").dataset.chrome === "hidden"
      && title !== null && getComputedStyle(title).visibility === "hidden";
  })()`), "playback chrome auto-hide and title visibility");
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:120,y:220}});
  await until(() => ui.evaluate('document.querySelector("#app").dataset.chrome === "shown"'), "pointer wakes chrome");
  results.push({ check: "controls fit the minimum window and auto-hide wakes on pointer movement", status: "PASS" });

  assert.equal(await ui.evaluate('getComputedStyle(document.querySelector("#center-play")).visibility'), "visible");
  await ui.click('#center-play button[aria-label="Pause"]');
  await until(() => ui.evaluate('Boolean(document.querySelector("#center-play button[aria-label=Play]"))'), "pause reveals center play button");
  await ui.click("#center-play button");
  await until(async () => (await ui.mpv("get_property", "pause")) === false, "center play button resumes playback");
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:120,y:220}});
  for (const paused of [true, false, true, false]) {
    for (const type of ["keyDown", "keyUp"]) {
      await ui.cdp({method:"Input.dispatchKeyEvent",params:{type,key:" ",windowsVirtualKeyCode:32,...(type === "keyDown" ? {text:" "} : {})}});
    }
    await until(async () => (await ui.mpv("get_property", "pause")) === paused, `Space ${paused ? "pauses" : "resumes"} after mouse-resuming at center`);
  }
  const remaining = 'button[aria-label="Toggle remaining time"]';
  const remainingText = () => ui.evaluate(`document.querySelector(${JSON.stringify(remaining)}).textContent.startsWith("-")`);
  await ui.click(remaining);
  const shownRemaining = await remainingText();
  for (const paused of [true, false]) {
    for (const type of ["keyDown", "keyUp"]) {
      await ui.cdp({method:"Input.dispatchKeyEvent",params:{type,key:" ",windowsVirtualKeyCode:32,...(type === "keyDown" ? {text:" "} : {})}});
    }
    await until(async () => (await ui.mpv("get_property", "pause")) === paused, `Space ${paused ? "pauses" : "resumes"} while a clicked button keeps focus`);
  }
  assert.equal(await remainingText(), shownRemaining, "Space must not press a button focused by a click");
  await ui.click(remaining);
  await ui.evaluate('document.activeElement?.blur()');
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:120,y:220}});
  for (const type of ["keyDown", "keyUp"]) {
    await ui.cdp({method:"Input.dispatchKeyEvent",params:{type,key:"m",windowsVirtualKeyCode:77,...(type === "keyDown" ? {text:"m"} : {})}});
  }
  await until(async () => (await ui.mpv("get_property", "mute")) === true, "mute shortcut works after center resume");
  for (const type of ["keyDown", "keyUp"]) {
    await ui.cdp({method:"Input.dispatchKeyEvent",params:{type,key:"m",windowsVirtualKeyCode:77,...(type === "keyDown" ? {text:"m"} : {})}});
  }
  await until(() => ui.evaluate('document.querySelector("#app").dataset.chrome === "hidden"'), "controls auto-hide after resuming at the center");
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:140,y:220}});
  await until(() => ui.evaluate('document.querySelector("#app").dataset.chrome === "shown"'), "wake before hidden queue drop");
  await ui.click('button[aria-label="Queue"]');
  await until(() => ui.evaluate('Boolean(document.querySelector("#queue"))'), "open queue for hidden drop check");
  await ui.evaluate('document.activeElement?.blur()');
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:120,y:220}});
  await until(() => ui.evaluate('document.querySelector("#app").dataset.chrome === "hidden"'), "hide chrome with queue open");
  await dropAtQueue();
  await delay(300);
  assert.equal(await ui.mpv("get_property", "playlist-count"), 1, "drop over hidden queue replaces instead of appending");
  await ui.cdp({method:"Input.dispatchMouseEvent",params:{type:"mouseMoved",x:140,y:220}});
  await until(() => ui.evaluate('document.querySelector("#app").dataset.chrome === "shown"'), "wake after hidden queue drop");
  await ui.click('button[aria-label="Queue"]');
  await until(() => ui.evaluate('!document.querySelector("#queue")'), "close queue after hidden drop check");
  const chapterMeta = path.join(output, "chapters.ffmeta");
  const chaptered = path.join(output, "chaptered.mkv");
  await writeFile(
    chapterMeta,
    ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=4000\ntitle=Intro\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=4000\nEND=8000\ntitle=Episode\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=8000\nEND=12000\ntitle=End Credits\n",
  );
  const madeChapters = spawnSync(
    "ffmpeg",
    ["-y", "-loglevel", "error", "-i", media, "-i", chapterMeta, "-map_metadata", "1", "-codec", "copy", chaptered],
    { encoding: "utf8", windowsHide: true },
  );
  assert.equal(madeChapters.status, 0, madeChapters.stderr);
  await invoke({ type: "open_paths", paths: [chaptered, queueMedia], append: false });
  await until(async () => (await ui.mpv("get_property", "path")) === chaptered, "chaptered media loaded");
  await ui.mpv("set_property", "pause", true);
  await ui.mpv("seek", 1, "absolute+exact");
  await until(() => ui.evaluate('document.querySelector("#skip-segment")?.textContent?.trim() === "Skip intro"'), "skip intro button appears");
  await ui.click("#skip-segment");
  await until(async () => Number(await ui.mpv("get_property", "time-pos")) >= 4 && await ui.evaluate('!document.querySelector("#skip-segment")'), "skip intro seeks to next chapter");
  await ui.mpv("seek", 9, "absolute+exact");
  await until(() => ui.evaluate('document.querySelector("#skip-segment")?.textContent?.trim() === "Next episode"'), "next episode button appears in end credits");
  await ui.click("#skip-segment");
  await until(async () => (await ui.mpv("get_property", "path")) === queueMedia, "next episode advances queue");
  results.push({ check: "chapter skip button skips intros and advances to the next episode in end credits", status: "PASS" });
  results.push({ check: "center pause and resume allow controls to auto-hide after pointer exit", status: "PASS" });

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
  assert.equal(await ui.evaluate(`(async () => {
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
  })()`), true, "buffering spinner replaces center play button while seeking and titles are standardized");
  results.push({ check: "buffering spinner replaces center play button while seeking", status: "PASS" });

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
