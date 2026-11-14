# Rust player verification

This is the historical verification record for the player-core migration at `6ed7c84`. Its React tests and benchmarks do not describe the later Rust interface. Current setup is in the [README](../README.md), and current verification is in the [interface migration record](rust-ui-migration.md).

The migration puts playback state, mpv event validation, file loading, queue operations, resume rules, seek scheduling, and preferences in Rust. React keeps the interface and temporary editing drafts. No layout or stylesheet source changed.

## Queue benchmark

Adding 50 local audio files, from a drop event until all files are present in mpv in the correct order and all entries appear in the rendered queue, is **8.1 times faster** in this run. The median elapsed time falls by **87.6%**.

| Release build | Median | Range | Measured runs |
| --- | ---: | --- | ---: |
| Previous TypeScript player | 409.8 ms | 392.3 to 425.8 ms | 7 |
| Rust player | 50.8 ms | 43.9 to 75.1 ms | 7 |

Each side ran seven times in alternating order, with the order reversed each pair. One warmup pair is excluded. Each launch uses a fresh WebView2 profile. The same 50 distinct 20-second silent WAV files are used on each side. Queued files are not decoded; the initial file is verified playing before the timed drop. Disk caches are warm. The 1 ms requested poll interval has Windows timer and scheduler overhead, so the numbers include observation latency. All 14 measured runs verified the actual filenames, order, and rendered item count. There were zero failed trials.

The benchmark uses optimized release builds on win32 10.0.26200 x64 with 12 logical CPUs. CPU utilization samples were 14% before the work and 10% after the timing runs. No builds or test suites ran during the reported queue benchmark.

A separate instrumented run observed candidate: 1 IPC fetches, 19.1 ms summed fetch wait; baseline: 50 IPC fetches, 199.6 ms summed fetch wait. These diagnostic timings are excluded from the chart and measured distribution. The old path waits for 50 separate webview-to-native requests and processes their UI events. The Rust path crosses that boundary once and sends the batch directly over mpv's pipe. The remaining cost includes mpv IPC, native state events, rendering, and the observation interval. This is an improvement from relocating batch orchestration, rather than a claim that Rust accelerates mpv decoding.

The startup benchmark found no measurable change. Median launch to confirmed audio playback was 1001.7 ms before and 1008.7 ms after, with overlapping ranges. There were seven measured runs per side and zero failures. Those startup measurements preceded the final integer-margin correction and removal of an unused frontend dialog permission; neither changes startup loading. No startup speedup is claimed.

Baseline executable SHA256: `1e20d61bda8b0db6c83394e5442ec9f74a8b3541c0f46bd6a0ee732284c02ed9`. It was built from `59c46d0` before the migration. Candidate executable SHA256: `fedb5b89448c9ffa47bc037d8691e9bbe4ee9fc557a31878b1c5447388446539`.

Raw evidence is in `src-tauri/target/queue-benchmark/queue.json`, `queue-profile.json`, and `src-tauri/target/startup-benchmark/startup.json`. Those build artifacts are ignored by Git. The inline chart is saved as `src-tauri/target/queue-benchmark/report.html`.

## Checks

All commands run from the repository root. Rust commands use the installed Cargo and MinGW bin directories on PATH.

| Status | Command | Exit code | Evidence |
| --- | --- | ---: | --- |
| PASS | `npm test` | 0 | 23 frontend tests across 3 files |
| PASS | `npm run build` | 0 | TypeScript and Vite production build |
| PASS | `cargo test --manifest-path src-tauri/Cargo.toml` | 0 | 15 Rust tests |
| PASS | `cargo clippy --manifest-path src-tauri/Cargo.toml -- -D warnings` | 0 | No lint findings |
| PASS | `cargo tauri build --no-bundle --ci --config src-tauri/tauri.conf.json` | 0 | Optimized executable with embedded UI |
| PASS | `./scripts/smoke-player.ps1 -Executable src-tauri/target/release/reel.exe` | 0 | Native startup opens a generated WAV and reports its correct duration |
| PASS | `node scripts/verify-subtitles.ts src-tauri/target/release/reel.exe` | 0 | 10 native integration checks, including real UI interaction, native action validation, saved preferences after restart, layout dimensions, and rendered subtitle pixels |
| PASS | `node scripts/benchmark-startup.ts src-tauri/target/rust-migration-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/queue-benchmark 7 queue` | 0 | 14 measured queue trials, zero failures |
| PASS | `node scripts/benchmark-startup.ts src-tauri/target/rust-migration-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/queue-benchmark 1 queue profile` | 0 | Separate transport trace, excluded from reported timings |
| PASS | `node scripts/benchmark-startup.ts src-tauri/target/rust-migration-baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/startup-benchmark 7` | 0 | 14 measured startup trials, zero failures |
| PASS | `git diff --check` | 0 | No whitespace errors |
| PASS | Installed-app reinstall, requested in the follow-up | 0 | Old executable removed by the uninstaller; new installer completed; installed binary and mpv resources verified; installed playback smoke passed |

The native release build still emits the existing MinGW resource-manifest warning, and Vite reports the existing bundle-size warning. Both builds succeed. Native file-picker selection and every window gesture have not been manually exercised. UI tests cover picker dispatch and keyboard/menu behavior; native tests cover actual file loading and playback.

## Review decisions

Redesign-from-first-principles made the Rust worker the single owner of playback state. Migrate-callers-then-delete-legacy-apis removed the raw mpv frontend API and the frontend dialog dependency. Minimize-reader-load kept rendering and interaction in the existing components. Prove-it-works required native tests, which exposed the rapid subtitle-edit race and mpv's integer-only margin property. Both now have regression tests.

The first native verification attempts failed while these issues were under investigation. A test setup also assumed APPDATA would override Windows known-folder paths. REEL_CONFIG_DIR now isolates the native configuration. The preferences file created by the unisolated test was moved into the ignored native evidence directory; the normal app folder has no new preferences file from this run. Later native verification passed using isolated configuration.


## Installed application

The follow-up request authorized uninstalling the old application and installing the new build. The installer was freshly generated with `cargo tauri build --ci` from `src-tauri`, exit 0. The old uninstaller ran with `/S /UPDATE` to remove application files while retaining application data, exit 0. The old executable was confirmed absent before installation. The fresh installer ran silently into the existing installation directory, exit 0.

Installed version remains `0.1.0` at `C:/Users/USER/AppData/Local/Reel/reel.exe`. The application data was backed up under the ignored build directory before removal. Every backed-up data file matched after reinstall. `node .agents/skills/reel-update/scripts/verify-installed.ts` passed, accepting only the documented NSIS bundle-marker difference. Both bundled mpv resources matched their source SHA256 values. The installed executable passed `scripts/smoke-player.ps1`, exit 0.
