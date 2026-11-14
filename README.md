# Reel

A media player for Windows. Rust owns the player core and Tauri 2 shell. React, TypeScript, shadcn/ui, and Tailwind CSS render the interface, built with Vite. mpv decodes and renders the media.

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

`src-tauri/src/main.rs` starts `mpv.exe` as a child of the app window with `--wid`. The webview is transparent and sits above the video. A bounded mailbox gives one Rust worker ownership of mpv commands, events, player state, and preferences. It opens command-line files during native startup, before React mounts.

`src-tauri/src/player.rs` validates mpv properties and owns playback actions, file and subtitle dispatch, resume rules, queue operations, volume, repeat, speed, and subtitle appearance. The worker coalesces consecutive seek previews while preserving final seeks as ordering barriers. Rust stores volume, the remaining-time display preference, and subtitle appearance in `%APPDATA%\app.reel.player\preferences.json`. On the first snapshot, it imports existing browser preferences once. Native preferences take precedence on later launches.

`ui/src/hooks/use-player.ts` subscribes to versioned `player-state` snapshots and `player-notice` messages. Components send tagged `player_action` requests, without raw mpv commands. Zod validates this IPC boundary. React owns presentation, window interaction, shortcuts, and temporary editing drafts. The layout and styles stay the same. The development-only browser preview simulates this semantic API. See [Rust player ownership](docs/rust-player.md) for the design and verification plan.

The UI primitives were generated with the official shadcn CLI, following its [Vite setup](https://ui.shadcn.com/docs/installation/vite). Add components from the repository root with `npx shadcn add <component>`. `components.json` configures the TypeScript aliases and stylesheet. Slider accessibility attributes and the buffered progress value are forwarded to the underlying Radix primitives.

Press `?` in the app to list the keyboard shortcuts.

Reel stores mpv's configuration and resume positions in `%APPDATA%\app.reel.player\mpv`. Put an `mpv.conf` in that folder to change rendering options.

## Test

From the repository root:

```powershell
npm test
npm run build
```

The frontend tests render React with the real shadcn components and substitute the Tauri IPC boundary. They cover state updates, semantic actions, queue controls, keyboard shortcuts, menus, native drop events, delayed snapshots, rapid subtitle edits, and StrictMode cleanup. Rust tests exercise the playback policies, command order, validation, failures, and preference migration. Native playback and window rendering require running the Windows app with mpv.

For a native smoke test, build the app with embedded frontend assets, then run the script from the repository root:

```powershell
cargo tauri build --debug --no-bundle --ci --config src-tauri/tauri.conf.json
./scripts/smoke-player.ps1
```

Alternatively, run the build command from `src-tauri` without `--config`. The script creates a temporary silent WAV, starts the bundled app, and queries mpv's control pipe to verify that Rust opened the command-line file. It closes the app and removes the temporary file afterward. This checks startup and playback integration; inspect the running app to verify visual rendering and window interactions.

For the Rust player behavior tests:

```powershell
cd src-tauri
cargo test
```


To verify native subtitle editing, persistence across restart, and rendered subtitle pixels:

```powershell
node scripts/verify-subtitles.ts src-tauri/target/release/reel.exe
```

To compare startup playback against a saved release binary, run alternating trials with isolated profiles. Both executables must have their bundled `mpv` directory beside them:

```powershell
node scripts/benchmark-startup.ts path/to/baseline/reel.exe src-tauri/target/release/reel.exe src-tauri/target/startup-benchmark 7
```

The benchmark excludes one warmup pair and records each run, failures, the median, and the range in `startup.json`. It measures launch to confirmed playback of a generated 20-second WAV. It does not measure interface readiness, video decoding throughput, or cold operating-system caches. Append `queue` to measure adding and displaying 50 audio files instead. The queue mode verifies every filename and its order in mpv, then waits for the rendered queue. See [migration verification](docs/rust-player-verification.md) for the measured results and full commands.

Native verification uses `REEL_CONFIG_DIR` to isolate Rust preferences and mpv configuration. Without that override, Reel uses the normal application configuration directory.
