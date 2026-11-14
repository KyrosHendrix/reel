import assert from "node:assert/strict";
import { once } from "node:events";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import os from "node:os";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import net from "node:net";
import path from "node:path";
import { performance } from "node:perf_hooks";
import { z } from "zod";

const [baseline, candidate, outputDirectory, count = "7", mode = "startup"] = process.argv.slice(2);
assert.ok(baseline && candidate && outputDirectory, "Usage: node scripts/benchmark-startup.ts baseline.exe candidate.exe output-directory [runs] [startup|ui|queue]");
assert.ok(mode === "startup" || mode === "ui" || mode === "queue");
const transportProfile = process.argv[7] === "profile";
const runs = Number(count);
assert.ok(Number.isInteger(runs) && runs >= (transportProfile ? 1 : 5));
await mkdir(outputDirectory, { recursive: true });
const scratch = await mkdtemp(path.join(path.resolve(outputDirectory), "startup-"));
const media = path.join(scratch, "sample.wav");
const samples = 8000 * 20;
const wav = Buffer.alloc(44 + samples * 2);
wav.write("RIFF", 0); wav.writeUInt32LE(wav.length - 8, 4);
wav.write("WAVEfmt ", 8); wav.writeUInt32LE(16, 16);
wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
wav.writeUInt32LE(8000, 24); wav.writeUInt32LE(16000, 28);
wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34);
wav.write("data", 36); wav.writeUInt32LE(samples * 2, 40);
await writeFile(media, wav);
const queueFiles = Array.from({ length: 50 }, (_, index) => path.join(scratch, `track-${index}.wav`));
if (mode === "queue") await Promise.all(queueFiles.map((file) => writeFile(file, wav)));
const responseSchema = z.object({ request_id: z.number().optional(), error: z.string().optional(), data: z.unknown().optional() });
const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

async function measure(executable: string, label: string, iteration: number) {
  const profile = path.join(scratch, `${label}-${iteration}`);
  await mkdir(profile, { recursive: true });
  const server = net.createServer();
  server.listen(0, "127.0.0.1"); await once(server, "listening");
  const address = server.address(); assert.ok(address && typeof address === "object");
  const port = address.port;
  await new Promise<void>((resolve) => server.close(() => resolve()));
  const startedAt = new Date().toISOString();
  const start = performance.now();
  const app = spawn(path.resolve(executable), [media], {
    cwd: path.dirname(path.resolve(executable)), windowsHide: true, stdio: "ignore",
    env: { ...process.env, APPDATA: path.join(profile, "roaming"), REEL_CONFIG_DIR: path.join(profile, "native"), WEBVIEW2_USER_DATA_FOLDER: path.join(profile, "webview"), ...(mode !== "startup" ? { WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` } : {}) },
  });
  let pipe: net.Socket | undefined;
  let debuggerSocket: WebSocket | undefined;
  let transportTrace: unknown;
  let browserProfile: unknown;
  let nativeReadyMs: number | undefined;
  let playbackReadyMs: number | undefined;
  let pipeReadyMs: number | undefined;
  let observerCpuStart = process.cpuUsage();
  let readinessUnavailable = 0;
  let nonSuccessResponses = 0;
  let frameWaitMs: number | undefined;
  let domReadyMs: number | undefined;
  let sequence = 0;
  let buffer = "";
  const pending = new Map<number, { resolve: (value: unknown) => void; reject: (reason: Error) => void }>();
  try {
    while (!pipe && performance.now() - start < 20000) {
      if (app.exitCode !== null) throw new Error(`Reel exited ${app.exitCode}`);
      const socket = net.createConnection(`\\\\.\\pipe\\reel-${app.pid}`);
      const connected = await new Promise<boolean>((resolve) => {
        socket.once("connect", () => resolve(true));
        socket.once("error", () => resolve(false));
      });
      if (connected) pipe = socket;
      else { socket.destroy(); await delay(10); }
    }
    assert.ok(pipe, "mpv control pipe did not open");
    pipeReadyMs = performance.now() - start;
    pipe.on("data", (chunk) => {
      buffer += chunk.toString();
      const lines = buffer.split("\n"); buffer = lines.pop() ?? "";
      for (const line of lines.filter(Boolean)) {
        const message = responseSchema.parse(JSON.parse(line));
        if (message.request_id === undefined) continue;
        const request = pending.get(message.request_id);
        pending.delete(message.request_id);
        if (message.error === "success") request?.resolve(message.data);
        else { nonSuccessResponses++; request?.reject(new Error(`mpv: ${message.error}`)); }
      }
    });
    const request = async (...command: (string | number)[]) => {
      const id = ++sequence;
      const result = new Promise<unknown>((resolve, reject) => pending.set(id, { resolve, reject }));
      pipe?.write(JSON.stringify({ command, request_id: id }) + "\n");
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        return await Promise.race([result, new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error("mpv request timeout")), 5000); })]);
      } finally { clearTimeout(timer); pending.delete(id); }
    };
    const readinessProperty = async (name: string) => {
      try { return await request("get_property", name); }
      catch (error) {
        if (error instanceof Error && error.message === "mpv: property unavailable") {
          readinessUnavailable++;
          return null;
        }
        throw error;
      }
    };
    let opened = false;
    while (performance.now() - start < 20000) {
      const loaded = await readinessProperty("path");
      const duration = await readinessProperty("duration");
      const position = await readinessProperty("time-pos");
      if (loaded === media && typeof duration === "number" && Math.abs(duration - 20) < 0.1 && typeof position === "number" && position >= 0.05) {
        opened = true; break;
      }
      await delay(10);
    }
    assert.ok(opened, "The actual sample must be decoded and playing inside the timed region");
    let elapsedMs = performance.now() - start;
    playbackReadyMs = elapsedMs;
    if (mode !== "startup") {
      const targets = z.array(z.object({ type: z.string(), webSocketDebuggerUrl: z.string().optional() }));
      const targetResponse = await fetch(`http://127.0.0.1:${port}/json/list`);
      const debuggerUrl = targets.parse(await targetResponse.json()).find((item) => item.type === "page")?.webSocketDebuggerUrl;
      assert.ok(debuggerUrl);
      debuggerSocket = new WebSocket(debuggerUrl); await once(debuggerSocket, "open");
      const callbacks = new Map<number, (value: unknown) => void>();
      const cdpMessage = z.object({ id: z.number().optional(), result: z.object({ result: z.object({ value: z.unknown().optional() }).optional(), exceptionDetails: z.unknown().optional() }).optional() });
      debuggerSocket.addEventListener("message", (event) => {
        const message = cdpMessage.parse(JSON.parse(event.data));
        if (message.id !== undefined) { callbacks.get(message.id)?.(message.result); callbacks.delete(message.id); }
      });
      let cdpSequence = 0;
      const evaluate = async (expression: string) => {
        const id = ++cdpSequence;
        const result = new Promise<unknown>((resolve) => callbacks.set(id, resolve));
        debuggerSocket?.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } }));
        let timer: ReturnType<typeof setTimeout> | undefined;
        try {
          const response = z.object({ result: z.object({ value: z.unknown().optional() }), exceptionDetails: z.unknown().optional() }).parse(await Promise.race([result, new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error("CDP timeout")), 10000); })]));
          assert.ok(!response.exceptionDetails, JSON.stringify(response.exceptionDetails));
          return response.result.value;
        } finally { clearTimeout(timer); callbacks.delete(id); }
      };
      let ready = false;
      while (performance.now() - start < 20000) {
        ready = Boolean(await evaluate('Boolean(document.querySelector("button[aria-label=Queue]"))'));
        if (ready) break;
        await delay(10);
      }
      assert.ok(ready);
      assert.equal(await evaluate('document.querySelector("#topbar span")?.textContent.trim()'), "sample.wav");
      if (mode === "ui") {
        domReadyMs = performance.now() - start;
        frameWaitMs = z.number().parse(await evaluate('new Promise(resolve => {const start=performance.now();requestAnimationFrame(() => requestAnimationFrame(() => resolve(performance.now()-start)))})'));
        elapsedMs = performance.now() - start;
      }
      if (transportProfile) browserProfile = await evaluate(`({
        navigation: performance.getEntriesByType("navigation").map(e => e.toJSON()),
        resources: performance.getEntriesByType("resource").map(e => ({name:e.name,duration:e.duration,transferSize:e.transferSize})),
        uiClockMs: performance.now(),
      })`);
      if (mode === "queue") {
        await evaluate('document.querySelector("button[aria-label=Queue]").click()');
        await delay(100);
        assert.equal(await evaluate('Boolean(document.getElementById("queue"))'), true);
        if (transportProfile) await evaluate(`(() => {
          const original = window.fetch;
          window.__reelTransportTrace = [];
          window.fetch = async (...args) => {
            const url = String(args[0]);
            const started = performance.now();
            try { return await original(...args); }
            finally { if (url.endsWith("/mpv") || url.endsWith("/player_action")) window.__reelTransportTrace.push({name:url.split("/").at(-1),ms:performance.now()-started}); }
          };
        })()`);
        const queueStart = performance.now();
        observerCpuStart = process.cpuUsage();
        await evaluate(`window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {event:"tauri://drag-drop",payload:{paths:${JSON.stringify(queueFiles)},position:{x:window.innerWidth*devicePixelRatio,y:0}}})`);
        let playlist: { filename: string }[] = [];
        const playlistSchema = z.array(z.object({ filename: z.string() }));
        while (performance.now() - queueStart < 20000) {
          playlist = playlistSchema.parse(await request("get_property", "playlist"));
          if (playlist.length === queueFiles.length + 1) break;
          await delay(1);
        }
        nativeReadyMs = performance.now() - queueStart;
        assert.deepEqual(playlist.map((entry) => entry.filename), [media, ...queueFiles]);
        let visible = false;
        while (performance.now() - queueStart < 20000) {
          const rendered = await evaluate('[...document.querySelectorAll("#queue li button:first-child")].map(e=>e.textContent.trim())');
          visible = JSON.stringify(rendered) === JSON.stringify([media, ...queueFiles].map(file => path.basename(file)));
          if (visible) break;
          await delay(1);
        }
        assert.ok(visible, "All files must also appear in the rendered queue");
        domReadyMs = performance.now() - queueStart;
        frameWaitMs = z.number().parse(await evaluate('new Promise(resolve => {const start=performance.now();requestAnimationFrame(() => requestAnimationFrame(() => resolve(performance.now()-start)))})'));
        elapsedMs = performance.now() - queueStart;
        if (transportProfile) {
          await delay(50);
          const trace = z.array(z.object({ name: z.string(), ms: z.number() })).parse(await evaluate("window.__reelTransportTrace"));
          assert.ok(trace.length > 0, "Profiling must observe actual IPC requests");
          transportTrace = trace;
        }
      }
    }
    assert.equal(nonSuccessResponses, readinessUnavailable, "Only expected startup property-unavailable responses are allowed");
    const observerCpu = process.cpuUsage(observerCpuStart);
    await request("quit");
    console.log(`${label} ${iteration}: ${elapsedMs.toFixed(1)} ms, ${mode === "queue" ? "verified all 50 files in order and displayed" : mode === "ui" ? "verified WAV playing, correct UI title, and two animation frames" : "verified 20s WAV playing"}`);
    return { label, iteration, startedAt, processId: app.pid, elapsedMs, nativeReadyMs, playbackReadyMs, pipeReadyMs, domReadyMs, frameWaitMs, observerCpuMs: (observerCpu.user + observerCpu.system) / 1000, readinessUnavailable, nonSuccessResponses, verified: true, ...(transportProfile ? { transportTrace, browserProfile } : {}) };
  } finally {
    debuggerSocket?.close();
    pipe?.destroy();
    if (app.exitCode === null) {
      await Promise.race([new Promise((resolve) => app.once("exit", resolve)), delay(1500)]);
      if (app.exitCode === null) app.kill();
    }
  }
}

const measurements: Awaited<ReturnType<typeof measure>>[] = [];
const failures: string[] = [];
for (let iteration = 0; iteration <= runs; iteration++) {
  for (const [label, executable] of iteration % 2 ? [["candidate", candidate], ["baseline", baseline]] : [["baseline", baseline], ["candidate", candidate]]) {
    try {
      const result = await measure(executable, label, iteration);
      if (iteration > 0) measurements.push(result);
    } catch (error) { failures.push(`${label} ${iteration}: ${String(error)}`); }
  }
}
const summaries = ["baseline", "candidate"].map((label) => {
  const values = measurements.filter((item) => item.label === label).map((item) => item.elapsedMs).sort((a, b) => a - b);
  return { label, runs: values.length, medianMs: values[Math.floor(values.length / 2)], minMs: values[0], maxMs: values.at(-1) };
});
await writeFile(path.join(outputDirectory, `${mode}${transportProfile ? "-profile" : ""}.json`), JSON.stringify({ platform: `${os.platform()} ${os.release()} ${os.arch()}`, logicalCpus: os.cpus().length, baselineSha256: createHash("sha256").update(await readFile(baseline)).digest("hex"), candidateSha256: createHash("sha256").update(await readFile(candidate)).digest("hex"), transportProfile, metric: mode === "queue" ? "Drop 50 audio files until verified in mpv, displayed by name and order, and two animation frames" : mode === "ui" ? "Process launch to verified audio playback, correct UI title, and two animation frames" : "Process launch to verified command-line audio playback", units: "ms", warmupPairs: 1, freshProfilePerRun: true, pollIntervalMs: mode === "queue" ? 1 : 10, measurements, summaries, failures }, null, 2));
console.log(JSON.stringify({ summaries, failures }, null, 2));
assert.equal(failures.length, 0);
assert.ok(summaries.every((item) => item.runs === runs));
