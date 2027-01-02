<p align="center">
  <img src="ui/public/logo.svg" width="84" alt="Reel logo">
</p>

<h1 align="center">Reel</h1>

<p align="center">
  A minimal video and music player for Windows, built in Rust with Tauri 2, Yew, and mpv.
</p>

<p align="center">
  <img src="docs/images/reel.jpg" alt="Reel playing an episode with subtitles, title, progress bar, and playback controls">
</p>

## Install

Download `Reel_<version>_x64-setup.exe` from the [latest release](https://github.com/KyrosHendrix/reel/releases/latest). Release builds check GitHub for signed updates on launch and hourly, then install silently after the last Reel window closes. Releases publish when the Release Reel workflow runs manually from `main` (keep `TAURI_SIGNING_PRIVATE_KEY` backed up privately and in Actions secrets).

## Features

- Plays local video, audio, folders, and URLs through [mpv](https://mpv.io), with Resume Positions for long Media.
- Adds Later Episodes from the same folder to the Queue, restores your Saved Queue, and saves or exports `.m3u8` Playlists.
- Detects intros and credits locally from episode audio and shows a Skip Prompt; mark an intro under Video adjustments to teach a series.
- Customizes Subtitle Appearance (font, size, color, outline, and position), audio and subtitle delay, aspect ratio, rotation, scaling, screenshots, and Cinema Mode.
- Works from the keyboard; press `?` in Reel for every shortcut (`Space` or `K` to play and pause, `Left` or `Right` and `J` or `L` to seek, `Up` or `Down` for volume, `P` or `N` for previous and next, `Q` for Queue, `C` or `A` for subtitles and audio, `F` for fullscreen, `S` for screenshot, `Ctrl+O` to open).

## Your data

Reel stores all user data in `%APPDATA%\app.reel.player`:

| File | Contents |
| --- | --- |
| `preferences.json` | Settings and Subtitle Appearance |
| `queue.json` | Saved Queue |
| `playlists.json` | Named Playlists |
| `intro-ranges.json` | Saved Intros you marked |
| `markers.json` | Detected intros, credits, and Ignored Intros |
| `intro-prints.json` | Learned Intro audio fingerprints (up to two per series and season) |
| `mpv\` | mpv configuration (`mpv.conf`) and Resume Positions |

## Build and run

Install Rust and the [Windows Tauri prerequisites](https://tauri.app/start/prerequisites/), then run from the repository root:

```powershell
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
cargo install tauri-cli --version "^2" --locked
./scripts/fetch-mpv.ps1
cargo tauri dev --config src-tauri/tauri.conf.json
```

Build the installer (written to `src-tauri/target/release/bundle/nsis`):

```powershell
cargo tauri build --ci --config src-tauri/tauri.conf.json
```

## Docs

- [GLOSSARY.md](GLOSSARY.md): domain terms
- [docs/rust-player.md](docs/rust-player.md): interface contract and playback worker ownership
- [docs/adr/](docs/adr/): architecture decision records
