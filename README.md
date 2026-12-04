# Reel

A Windows media player built in Rust. Yew renders the interface as WebAssembly inside a transparent Tauri 2 webview. mpv decodes and renders the media beneath it. The application does not use React, TypeScript, Vite, or npm to build.

## Build and run

Install Rust, the Windows Tauri prerequisites, and these tools:

```powershell
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
cargo install tauri-cli --version "^2" --locked
```

Download mpv from the repository root:

```powershell
./scripts/fetch-mpv.ps1
```

Run the application from the repository root:

```powershell
cargo tauri dev --config src-tauri/tauri.conf.json
```

Build the installer:

```powershell
cargo tauri build --ci --config src-tauri/tauri.conf.json
```

Tauri runs Trunk to compile the Rust interface into `dist`. The installer is written to `src-tauri/target/release/bundle/nsis`. No Node.js installation is required for these application builds.

## Test

Run the Rust behavior tests, the source-language gate, and the no-comments lint:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path ui/Cargo.toml --lib
./scripts/check-rust.ps1
./scripts/check-rust.tests.ps1
./scripts/check-comments.ps1
./scripts/check-comments.tests.ps1
```

Build with embedded assets before native integration tests:

```powershell
cargo tauri build --debug --no-bundle --ci --config src-tauri/tauri.conf.json
./scripts/smoke-player.ps1
```

The smoke test launches Reel with `--quiet`, which keeps the window and startup error dialogs hidden for automation.

The native developer tools live in the `crates/reel-verify` Rust project and are not part of the application. To run the native UI verification:

```powershell
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe --player-features
```

The check requires `ffmpeg` on PATH. It drives the running WebView2 interface, checks the actual mpv process, restarts the app to check persistence, and saves screenshots and results under `src-tauri/target/subtitle-proof`, or `src-tauri/target/player-feature-proof` with `--player-features`. It covers subtitle editing, queue operations, sliders, shortcuts, keyboard menus, window controls, file-drop events, stale snapshots, compact layout, and auto-hide.

The `benchmark-startup` binary in the same project compares two saved executables:

```powershell
cargo run --release --manifest-path crates/reel-verify/Cargo.toml --bin benchmark-startup -- baseline.exe candidate.exe output-directory [runs] [startup|ui|queue] [profile]
```

The [previous player-core measurements](docs/rust-player-verification.md) describe an older React-based release, not this interface migration. The [Rust interface benchmark](docs/rust-ui-benchmark.md) found no measurable end-to-end change in the tested startup and queue paths. Both ran the earlier TypeScript versions of these tools.

## Code and data

The [glossary](GLOSSARY.md) defines the project's domain terms. [Decision records](docs/adr) explain the choices behind the [Rust interface in a webview](docs/adr/0001-rust-interface-in-transparent-webview.md) and the [single player worker](docs/adr/0002-single-player-worker.md).

- `crates/reel-model` defines the shared Rust actions, snapshots, and preferences.
- `src-tauri/src/main.rs` owns the window, mpv process, command mailbox, and Tauri commands.
- `src-tauri/src/player.rs` owns playback policy, queue operations, resume rules, and preference persistence.
- `ui/src/app.rs` renders the Rust interface and handles temporary drafts and interaction.
- `ui/src/bridge.rs` binds Rust WebAssembly to Tauri's JavaScript APIs.
- `ui/style.css` preserves the compact glass layout without Tailwind or a CSS build step.

Press `?` in Reel to see the keyboard shortcuts.

SRT subtitles default to Arial Bold with a soft shadow. Reel keeps italics where the subtitle file marks them. Open **Subtitles and audio → Appearance…** to change the font or set **Outline** to `0` for the shadow without changing your other settings.

Reel stores preferences in `%APPDATA%\app.reel.player\preferences.json`. mpv configuration and resume positions remain in `%APPDATA%\app.reel.player\mpv`. Put `mpv.conf` in that directory to change rendering options. Existing native preferences take precedence over the one-time import of older webview preferences. Beside the preferences, `queue.json` holds the saved queue, `playlists.json` the named playlists, `intro-ranges.json` the saved intros, `markers.json` detected intros and credits, including ignored intros, and `intro-prints.json` the learned intros: audio fingerprints, at most two for each series and season.

## Intro detection

Reel finds an intro by matching audio, entirely on your computer. It compares an episode with other episodes of the same season in its folder. When that finds nothing, it looks for an intro it has already learned for the series, from an earlier detection or from an intro you marked. So the first episode Reel ever sees of a series, alone in its folder, has no detected intro. Mark its start and end under Video adjustments, Intro timing, and Reel can find the same opening in other episodes. The same menu says why a file has no intro.

Native tests use `REEL_CONFIG_DIR` and a separate WebView2 profile to avoid changing your application data. The [interface migration record](docs/rust-ui-migration.md) describes the design and verification limits.
