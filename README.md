# Reel

A media player for Windows. The shell is Rust with Tauri 2. The interface uses React, TypeScript, shadcn/ui, and Tailwind CSS, built with Vite. mpv decodes and renders the media.

## Set up

1. Install Node.js 22.12 or newer, Rust, the Tauri CLI, and the Windows Tauri prerequisites. Install frontend dependencies from the repository root:

   ```powershell
   npm ci
   ```

2. Download mpv into `src-tauri/mpv`:

   ```powershell
   ./scripts/fetch-mpv.ps1
   ```

3. Run the app from `src-tauri`. Tauri starts Vite on port 1420:

   ```powershell
   cargo tauri dev
   ```

4. Build the installer. Tauri typechecks and builds the frontend into `dist` first:

   ```powershell
   cargo tauri build
   ```

   The installer is written to `src-tauri/target/release/bundle/nsis`.

## How it works

`src-tauri/src/main.rs` starts `mpv.exe` as a child of the app window with `--wid`. The webview is transparent and sits above the video. The app sends commands to mpv over its JSON IPC pipe and forwards mpv's property changes to the interface as `mpv` events.

`ui/src/hooks/use-player.ts` owns playback state, commands, and listener cleanup. `ui/src/lib/player-state.ts` validates IPC payloads with Zod and derives TypeScript types from those schemas. `ui/src/App.tsx` handles window interaction and shortcuts. Player controls, queue, and track menus compose the shadcn/ui primitives in `ui/src/components/ui`.

The UI primitives were generated with the official shadcn CLI, following its [Vite setup](https://ui.shadcn.com/docs/installation/vite). Add components from the repository root with `npx shadcn add <component>`. `components.json` configures the TypeScript aliases and stylesheet. Slider accessibility attributes and the buffered progress value are forwarded to the underlying Radix primitives.

Press `?` in the app to list the keyboard shortcuts.

Reel stores mpv's configuration and resume positions in `%APPDATA%\app.reel.player\mpv`. Put an `mpv.conf` in that folder to change rendering options.

## Test

From the repository root:

```powershell
npm test
npm run build
```

The frontend tests render React with the real shadcn components and substitute the Tauri IPC boundary. They cover property updates, file loading and resume commands, queue actions, keyboard shortcuts, menus, native drop events, and StrictMode cleanup. Native playback and window rendering require running the Windows app with mpv.

For a native smoke test, build the app with embedded frontend assets, then run the script from the repository root:

```powershell
cargo tauri build --debug --no-bundle --ci --config src-tauri/tauri.conf.json
./scripts/smoke-player.ps1
```

Alternatively, run the build command from `src-tauri` without `--config`. The script creates a temporary silent WAV, starts the bundled app, and queries mpv's control pipe to verify that React opened the command-line file. It closes the app and removes the temporary file afterward. This checks startup and playback integration; inspect the running app to verify visual rendering and window interactions.

For the Rust resume rule:

```powershell
cd src-tauri
cargo test
```
