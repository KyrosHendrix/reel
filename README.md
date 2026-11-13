# Reel

A media player for Windows. The shell is Rust (Tauri), the interface is plain HTML, CSS and JavaScript, and mpv decodes and renders the media.

## Set up

1. Download mpv into `src-tauri/mpv`:

   ```powershell
   ./scripts/fetch-mpv.ps1
   ```

2. Run the app from `src-tauri`:

   ```powershell
   cargo tauri dev
   ```

3. Build the installer:

   ```powershell
   cargo tauri build
   ```

   The installer is written to `src-tauri/target/release/bundle/nsis`.

## How it works

`src-tauri/src/main.rs` starts `mpv.exe` as a child of the app window with `--wid`. The webview is transparent and sits above the video. The app sends commands to mpv over its JSON IPC pipe and forwards mpv's property changes to the interface as `mpv` events. `ui/app.js` holds all player behaviour.

Press `?` in the app to list the keyboard shortcuts.

Reel stores mpv's configuration and resume positions in `%APPDATA%\app.reel.player\mpv`. Put an `mpv.conf` in that folder to change rendering options.

## Test

```powershell
cd src-tauri
cargo test
```
