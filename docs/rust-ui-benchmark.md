# Rust interface benchmark

No measurable end-to-end performance difference in these workloads. The median shifts are smaller than run-to-run variation, ranges overlap, and none of the exact two-sided rank-sum tests reaches p < 0.05. This is not proof that the two interfaces have identical performance.

## Results

Nine measured runs per version and metric, with one excluded warmup pair per metric. Lower is better.

| Metric | Before, median and range | After, median and range | Exact rank-sum p |
| --- | --- | --- | ---: |
| Verified audio playback | 1118.8 ms, 1082.1 to 1145.9 | 1103.1 ms, 1077.2 to 1122.5 | 0.077 |
| Verified playback and UI | 1123.8 ms, 1110.3 to 1179.4 | 1109.3 ms, 1094.8 to 1169.3 | 0.297 |
| 50-file queue and display | 65.7 ms, 54.6 to 78.5 | 65.8 ms, 60.7 to 71.5 | 0.931 |

All 54 measured trials and six warmup trials passed their work checks. There were zero failed trials or unexpected mpv errors. The 204 non-success responses in measured trials were explicitly counted, expected `property unavailable` replies while startup polling waited for media properties. Every other non-success reply rejects the trial.

The baseline is the saved optimized release from before the interface port, with a Rust player core and React interface. The candidate is the optimized release with the Rust/Yew interface. This does not compare against the much older TypeScript player core.

## What was timed

- Playback starts immediately before spawning Reel and ends when mpv confirms the generated file path, a 20-second duration, and a playback position of at least 50 ms.
- Playback and UI verification includes that playback check, the correct media title in the rendered interface, and two animation-frame callbacks. The observer checks playback first, then attaches to WebView2. It measures the combined verified path, not the earliest moment that the interface becomes interactive.
- Queue timing begins before emitting the Tauri drop event for 50 distinct audio files. It ends after mpv contains all 51 paths in the correct order, the interface renders every filename in the same order, and two animation-frame callbacks complete. The initial file is already playing. Queued files are not decoded.

Each generated WAV is 320,044 bytes. The queue adds 50 paths referring to about 16 MB of fixture data, but does not read or decode that entire payload during the queue interval. This is not disk throughput or playback FPS.

Polling requests 10 ms delays for startup and 1 ms for queue checks. Windows scheduling, IPC, CDP observation, and frame callbacks remain part of the numbers. Animation-frame callbacks are a paint opportunity, not proof of exact pixel presentation time.

## Checklist evidence

1. **Limiter.** In measured runs, the mpv pipe appears about 0.50 seconds after launch, and verified playback takes about 1.10 seconds. Native startup and first audio playback dominate the combined path. Profile-only resource traces show interface assets loading in roughly 5 to 15 ms per resource, while initial snapshot requests wait about 130 to 256 ms. This points to process and engine readiness, not asset transfer bandwidth. The native wait is in `Engine::start`, `Conn::connect`, and the command worker in `src-tauri/src/main.rs`.

   Queue membership reaches mpv at median 15.4 ms before and 15.2 ms after. The combined verified path takes about 66 ms. Profile-only runs observe one `player_action` IPC request per batch on both versions, taking 19.6 ms before and 23.6 ms after. Queue orchestration already lived in Rust before this port. Snapshot propagation, rendering, CDP checks, and the frame wait account for the remaining observed path. The measured frame-wait medians are 7.3 and 8.2 ms. These separate medians are not additive stage estimates.

   A separate per-process CPU sample recorded WebView2 as the largest CPU consumer by process name, ahead of mpv and Reel. It also sampled unrelated desktop applications, so it is not a per-version CPU comparison. Observer CPU is recorded per trial. Queue observer CPU has a median of zero at Windows accounting granularity, with occasional samples up to 31 ms; zero does not mean no CPU work. The generator is sequential and does not sustain a core at saturation. The short queue result includes an observation floor, so smaller isolated renderer differences may be hidden.

2. **Production configuration.** Both executables are optimized release builds with embedded assets. Both use identical mpv and WebView2Loader files and the same media fixtures. No debug Rust binaries or Vite development server were used. UI and queue observation enable the same WebView2 remote-debugging flag on both sides. Startup-only runs do not enable it. Both sides use fresh isolated native and WebView2 profiles. OS caches remain warm.

3. **Physical limits.** No throughput claim is made. Adding 50 paths at about 66 ms does not imply reading 16 MB in that interval. The approximately 14 ms difference in the combined launch medians is smaller than the observed spread and the approximately 1.1-second native readiness path. A large overall speedup would require reducing that unchanged path, not only replacing interface code.

4. **Errors and correct output.** Unexpected mpv errors now reject the measurement instead of silently becoming null. Startup probes count unavailable properties separately. Every timed trial checks actual playback or complete native and rendered queue contents. Failure lists are empty.

5. **Repeatability.** Each metric uses nine trials per version, alternating the pair order on each iteration. One warmup pair is excluded. The report includes medians, full ranges, and exact two-sided Mann-Whitney rank-sum permutation tests over all 48,620 allocations of the 18 observations. The calculation self-checks tied samples at p = 1 and separated three-element samples at p = 0.1. No metric shows a statistically distinguishable change here.

6. **User relevance.** Launch-to-playback and launch-to-verified-playback-and-interface are end-to-end paths. Queue membership alone is recorded beside the full displayed-queue path. The roughly 15 ms native queue completion is only part of the roughly 66 ms observed whole. There is no isolated helper speedup to extrapolate.

7. **Work inside the interval.** Playback is decoded and advancing before the startup timer stops. Queue timing starts before the drop request and ends only after both mpv and the rendered interface contain the expected filenames and order. Merely accepting a request or returning the right item count is insufficient.

## Host and noise

Windows 10.0.26200 x64, AMD Ryzen 5 3600, 12 logical CPUs. `nproc` reported 12. `uptime` is unavailable in this Windows shell; Windows processor load samples were 46% initially, 18% at a later pre-run check, and 27% after the measurements.

Unrelated desktop applications remained open. Sampled activity included T3 Code, browsers, and Explorer. No builds, tests, or CPU profiler ran during the reported timing trials. The versions were interleaved to share background drift. All profiling runs were separate and excluded. For claims smaller than this noise, rerun on an otherwise idle host.

## Commands and checks

Each benchmark command below passed with exit code 0. Each timed command completed 18 measured trials and two warmup trials.

```powershell
node scripts/benchmark-startup.ts src-tauri/target/rust-ui-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/rust-ui-benchmark 9 startup
node scripts/benchmark-startup.ts src-tauri/target/rust-ui-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/rust-ui-benchmark 9 ui
node scripts/benchmark-startup.ts src-tauri/target/rust-ui-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/rust-ui-benchmark 9 queue
```

Separate diagnostic commands also passed with exit code 0. Their timings are excluded:

```powershell
node scripts/benchmark-startup.ts src-tauri/target/rust-ui-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/rust-ui-benchmark 1 ui profile
node scripts/benchmark-startup.ts src-tauri/target/rust-ui-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/rust-ui-benchmark 1 queue profile
```

PASS, exit 0: `git diff --check`.
PASS, exit 0: `pwsh -NoProfile -File scripts/check-rust.ps1`.

## Artifacts and identity

[All measured trials](rust-ui-benchmark-runs.tsv) are retained with this report. Detailed JSON, profiling traces, generated fixtures, and the CPU sampling script are under the ignored `src-tauri/target/rust-ui-benchmark` directory:

- `startup.json`, `ui.json`, and `queue.json`.
- `ui-profile.json`, `queue-profile.json`, and `cpu-profile.json`.
- `analysis.json` contains the rank-sum results and stage summaries.

Baseline executable SHA256: `7c0f3bcd53cee041ecd493c15a130b46ccb8c469b0d668b8546958e617b1b711`.

Candidate executable SHA256: `8a2f0a6768217901101f26174f798790ecdcc11aaf6ebbb28174b5fec1d6a70a`.

Both mpv executables SHA256: `3ea89fe7a4284b25dff3c72e1bde83e27324c90cfc4a074fe679293d19ee7c85`.

The benchmark changes only developer measurement code and documentation. It does not change the application, preferences, or installation.

Not measured: cold OS-cache startup, video decode throughput, dropped frames, steady-state CPU, memory, or GPU use.
