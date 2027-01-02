<p align="center">
  <img src="ui/public/logo.svg" width="96" alt="Reel logo">
</p>

<h1 align="center">Reel</h1>

<p align="center">
  A clean, minimal video and music player for Windows.<br>
  Open a file and watch. The controls stay out of the way until you need them.
</p>

<p align="center">
  <img src="docs/images/reel.jpg" alt="Reel playing an episode with subtitles, the title, progress bar, and playback controls along the bottom">
</p>

## What it does

- **Plays almost anything.** Video and audio files, and URLs, using [mpv](https://mpv.io) underneath.
- **Picks up where you left off.** Close a long video halfway through, and it reopens at the same spot.
- **Lines up the next episodes.** Open episode 3 of a series and the later episodes in that folder join the queue.
- **Offers to skip intros and credits.** Reel finds a series' opening by listening to the audio of its episodes, on your computer only. It asks before skipping and never skips on its own.
- **Remembers your queue.** Reorder it, repeat one or all, save it as a playlist, or export it as `.m3u8`. Reel restores it the next time you open the app.
- **Shows subtitles your way.** Pick the font, size, colour, outline, and position. Add a subtitle file and adjust subtitle or audio delay.
- **Adjusts the picture.** Aspect ratio, rotation, scaling, screenshots, and keep-on-top.
- **Cinema Mode** locks the controls so a stray click or key press can't interrupt a film.
- **Works from the keyboard.** Press `?` in Reel to see every shortcut.

| Key | Action | Key | Action |
| --- | --- | --- | --- |
| `Space` / `K` | Play or pause | `F` / `F11` | Full screen |
| `←` / `→` | Seek 5 seconds | `Q` | Show the queue |
| `J` / `L` | Seek 10 seconds | `C` / `A` | Cycle subtitles / audio |
| `↑` / `↓` | Volume | `S` | Screenshot |
| `P` / `N` | Previous / next | `Ctrl+O` | Open a file |

<p align="center">
  <img src="docs/images/reel-queue.jpg" alt="The queue panel listing five episodes of one series, added automatically when the first was opened">
  <br><sub>Open one episode and the rest of the season lines up in the queue.</sub>
</p>

## Install

Run `Reel_<version>_x64-setup.exe` from the [latest release](https://github.com/KyrosHendrix/reel/releases/latest) or build it below. Versions through 0.1.3 need one manual upgrade.

Release builds check GitHub on launch and hourly until an update downloads. Reel verifies the signed installer and version, then installs silently after playback shuts down when the last Reel window closes. Open Reel again to use the new version. Offline checks do not block playback. Debug builds and `--quiet` skip updates.

Each push to `main` starts a Windows release build. A newer push supersedes an unfinished build. The workflow adds its run number to the source patch version and publishes the installer and `latest.json`. Keep the signing key backed up privately and in the Actions secret `TAURI_SIGNING_PRIVATE_KEY`. Changing the public key without a transition release strands existing installations.

## Tips

- **No intro found?** Reel needs another episode of the same season in the folder, or an intro it has already learned for that series. For the first episode of a new series, mark the intro yourself under **Video adjustments → Intro timing**. Reel then finds the same opening in the other episodes. That menu also says why a file has no intro.
- **Subtitle style.** SRT subtitles default to Arial Bold with a soft shadow and keep the italics the file marks. Change this in **Subtitles and audio → Appearance…**. Set **Outline** to `0` for a shadow with no outline.

## Your data

Reel keeps everything in `%APPDATA%\app.reel.player`:

| File | Holds |
| --- | --- |
| `preferences.json` | Your settings, including subtitle appearance |
| `queue.json` | The saved queue |
| `playlists.json` | Your named playlists |
| `intro-ranges.json` | Intros you marked yourself |
| `markers.json` | Detected intros and credits, including ones you dismissed |
| `intro-prints.json` | Learned intros: audio fingerprints, at most two per series and season |
| `mpv\` | mpv's configuration and resume positions. Put an `mpv.conf` here to change rendering options |

Native preferences take precedence over the one-time import of preferences from older versions.

## Build from source

Reel is written entirely in Rust. The interface is a [Yew](https://yew.rs) app compiled to WebAssembly, shown in a transparent [Tauri 2](https://tauri.app) window over mpv. No Node.js, npm, or TypeScript is involved.

Install Rust, the [Windows Tauri prerequisites](https://tauri.app/start/prerequisites/), and these tools:

```powershell
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
cargo install tauri-cli --version "^2" --locked
```

From the repository root, download mpv, then run Reel in development mode:

```powershell
./scripts/fetch-mpv.ps1
cargo tauri dev --config src-tauri/tauri.conf.json
```

Build the installer:

```powershell
cargo tauri build --ci --config src-tauri/tauri.conf.json
```

Tauri runs Trunk to compile the interface into `dist`, and writes the installer to `src-tauri/target/release/bundle/nsis`.

<details>
<summary><b>For developers: tests, tools, and code layout</b></summary>

### Tests

Run the Rust behaviour tests, the source-language gate, and the no-comments lint:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path ui/Cargo.toml --lib
./scripts/check-rust.ps1
./scripts/check-rust.tests.ps1
./scripts/check-comments.ps1
./scripts/check-comments.tests.ps1
```

Build with embedded assets before the native integration tests:

```powershell
cargo tauri build --debug --no-bundle --ci --config src-tauri/tauri.conf.json
./scripts/smoke-player.ps1
```

The smoke test launches Reel with `--quiet`, which keeps the window and startup error dialogs hidden. Native tests use `REEL_CONFIG_DIR` and a separate WebView2 profile, so they don't touch your data.

### Native UI verification

The developer tools live in `crates/reel-verify` and are not part of the application. This check needs `ffmpeg` on `PATH`:

```powershell
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe --player-features
```

It drives the running interface, checks the real mpv process, and restarts the app to check persistence. Screenshots and results go to `src-tauri/target/subtitle-proof`, or `src-tauri/target/player-feature-proof` with `--player-features`. It covers subtitle editing, queue operations, sliders, shortcuts, keyboard menus, window controls, file drops, stale snapshots, compact layout, and auto-hide.

`benchmark-startup` compares the startup of two saved executables:

```powershell
cargo run --release --manifest-path crates/reel-verify/Cargo.toml --bin benchmark-startup -- baseline.exe candidate.exe output-directory [runs] [startup|ui|queue] [profile]
```

### Code layout

The [glossary](GLOSSARY.md) defines the project's terms. [Decision records](docs/adr) explain the choices behind the [Rust interface in a webview](docs/adr/0001-rust-interface-in-transparent-webview.md), the [single player worker](docs/adr/0002-single-player-worker.md), and [learning intros per series](docs/adr/0003-learn-intros-per-series.md).

- `crates/reel-model`: shared actions, snapshots, and preferences.
- `src-tauri/src/main.rs`: the window, the mpv process, file dialogs, and Tauri commands.
- `src-tauri/src/worker.rs`: the mpv pipes, the command mailbox, and the updates sent to the interface.
- `src-tauri/src/player.rs`: playback policy, queue operations, resume rules, and saved preferences.
- `src-tauri/src/player/queue.rs`: the saved queue, playlists, and the JSON file helpers.
- `src-tauri/src/player/markers.rs`: the audio fingerprint, intro and credits detection, and the episodes that join the queue.
- `src-tauri/src/player/markers/learned.rs`: the intros Reel has learned for each series and season.
- `src-tauri/src/updates.rs`: the update check, download, and install.
- `src-tauri/src/job.rs`: ends mpv when Reel crashes or is killed.
- `ui/src/app.rs`: the interface, its temporary drafts, and interaction.
- `ui/src/lib.rs`, `skip.rs`, and `title.rs`: interface logic that runs in host tests, such as shortcuts, skip prompts, and clean titles.
- `ui/src/bridge.rs`: the binding between Rust WebAssembly and Tauri's JavaScript APIs.
- `ui/style.css`: the compact glass layout, with no Tailwind or CSS build step.

</details>
