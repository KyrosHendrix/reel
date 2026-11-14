# Rust interface migration

## Goal and checks

Reel's application logic and interface must be Rust source. The release build must not invoke TypeScript, React, npm, or Vite. Rust must exceed all other source languages combined, counting the remaining developer tools. Keep the transparent Tauri window, mpv playback, compact glass controls, queue, subtitle appearance, keyboard shortcuts, file drops, and existing preference storage.

## Work list

- [x] Read the engineering principles and map UI, IPC, storage, build, and tests.
- [x] Capture baseline: 15 Rust tests, 23 frontend tests, and 10 native subtitle checks pass.
- [x] Compare designs and choose Rust/Yew WebAssembly inside Tauri.
- [x] Share Rust actions, snapshots, and preferences between UI and native code.
- [x] Port presentation and interaction to Rust.
- [x] Replace the frontend build and remove the old application.
- [x] Verify real UI interactions, persistence, layout, and native playback.
- [x] Update setup instructions and report any remaining gaps.
- skip: delegated cross-judge, the user did not request delegation.
- skip: commits, pushes, and installation, not requested for this migration.

## Design comparison

Candidate A uses Rust/Yew in the existing transparent webview. A shared `reel-model` crate defines the wire types. The native worker still owns playback and persisted preferences. Yew owns temporary interaction state and renders HTML with plain CSS. A small JavaScript binding accesses Tauri's window and event APIs. Trunk compiles Rust to WebAssembly and generates the browser loader.

Candidate B replaces Tauri with native Rust widgets. It removes the webview, but requires a new video embedding path, window lifecycle, layout, text rendering, and accessibility integration. Matching the existing glass design would require more work and introduce more playback risk.

Both eliminate TypeScript application code. Candidate A preserves the existing video and window integration and can reuse the current native UI verification. It wins on design preservation, migration risk, and independently testable units. Candidate B removes one runtime but changes more behavior. No parallel judge or graft was needed.

## Ownership

- `reel-model`: actions, state, preferences, and serialization.
- `src-tauri/src/player.rs`: playback policy and storage, unchanged ownership.
- `ui/src`: Rust presentation, temporary drafts, shortcuts, and webview integration.
- `ui/style.css`: design tokens, layout, glass, responsive and accessibility styles.

No profile, resume file, or installed binary is deleted. The largest risks are UI focus, rapid slider changes, event subscription order, and window sizing. Native verification covers these behaviors in the release executable. This migration replaces 26 TypeScript interface files with Rust modules and plain CSS. The two TypeScript developer scripts remain; they do not participate in the application build.

## Verification results

All commands run from the repository root. Each check below exited with code 0.

| Status | Command | Result |
| --- | --- | --- |
| PASS | `cargo test --manifest-path src-tauri/Cargo.toml` | 15 tests |
| PASS | `cargo test --manifest-path ui/Cargo.toml --lib` | 5 tests |
| PASS | `cargo clippy --manifest-path src-tauri/Cargo.toml -- -D warnings` | No lint findings |
| PASS | `cargo clippy --manifest-path ui/Cargo.toml --target wasm32-unknown-unknown -- -D warnings` | No lint findings |
| PASS | `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check` | Formatted |
| PASS | `cargo fmt --manifest-path ui/Cargo.toml -- --check` | Formatted |
| PASS | `cargo fmt --manifest-path crates/reel-model/Cargo.toml -- --check` | Formatted |
| PASS | `cargo tauri build --ci --config src-tauri/tauri.conf.json` | Optimized executable and NSIS installer |
| PASS | `node scripts/verify-subtitles.ts src-tauri/target/release/reel.exe` | 19 native checks |
| PASS | `pwsh -NoProfile -File scripts/smoke-player.ps1 -Executable src-tauri/target/release/reel.exe` | Generated WAV opens with the correct duration |
| PASS | `pwsh -NoProfile -File scripts/check-rust.ps1` | Rust is 64.3% of counted source bytes; no TypeScript UI |
| PASS | `pwsh -NoProfile -File scripts/check-rust.tests.ps1` | 3 checks, including rejection of a TypeScript UI file and a non-Rust majority |
| PASS | `npm ci --ignore-scripts` | Only the optional Zod development dependency |
| PASS | `git diff --check` | No whitespace errors |

The native checks cover startup, six subtitle settings, preference persistence after restart, reset, focus restoration, compact layout, external SRT loading, rendered subtitle pixels, queue selection/removal/repeat, keyboard shortcuts, sliders, menus, help input, delayed subtitle replies, stale/malformed state, native notices, file-drop events, fullscreen, pinning, minimum-window layout, auto-hide, international track names, and escaped markup.

The original native check caught oversized controls. The final controls measure 640 by 82 pixels. The first extended tests also needed corrections to model mpv keyframe snapping, an already-enabled remaining-time preference, and a complete Enter key event. Those were test-driver errors, not application fixes.

## Evidence

- Baseline executable and screenshots: `src-tauri/target/rust-ui-baseline`.
- Current native check output and screenshots: `src-tauri/target/subtitle-proof/results.json` and adjacent PNG files.
- Current language accounting: `src-tauri/target/rust-ui-verification/languages.txt`.
- Decision trail: [rust-ui-decisions.tsv](rust-ui-decisions.tsv).
- Installer: `src-tauri/target/release/bundle/nsis/Reel_0.1.0_x64-setup.exe`.

Release executable SHA256: `8a2f0a6768217901101f26174f798790ecdcc11aaf6ebbb28174b5fec1d6a70a`.

Installer SHA256: `049a2b1f8e2a952f97f0b34c0a689f337cfa1718ccafeb12b38cadbbd42cd10c`.

The gate counts Git-listed existing source files, including untracked additions. It includes tests and developer scripts. No language overrides or generated Rust padding were added. GitHub's chart cannot reflect these uncommitted changes until they are published and GitHub recounts them.

## Limits and review

The installed application and its data remain untouched. Installation, native picker selection, OS-level file dragging, titlebar dragging, and minimizing were not manually exercised. The drop checks inject Tauri drag events; they do not automate Windows Explorer. The tests compare layout dimensions and inspected screenshots, not pixel-identical rendering.

The standalone simulated browser preview was removed with React. `trunk serve` now serves the real Rust interface, which needs the Tauri playback connection.

The existing MinGW resource-manifest linker warning remains. It does not prevent the executable or installer from building. The [post-migration benchmark](rust-ui-benchmark.md) found no measurable end-to-end difference in playback startup, combined playback and UI verification, or the 50-file queue workload.

Type-system-discipline led to shared Rust wire types. Migrate-callers-then-delete-legacy-apis led to deleting the React application instead of keeping a second UI. Prove-it-works required the release-native checks rather than treating WebAssembly compilation as completion.

Self-reviewed against the connected code, native test artifacts, command results, and decision trail. No independent agent review was requested.
