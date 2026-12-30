- Reel is a Windows-only media player: a Yew (WebAssembly) interface in a transparent Tauri 2 webview over an external mpv process driven through a named pipe.
- `crates/reel-model` is shared by `src-tauri` (package `reel`) and `ui` (package `reel-ui`). Keep it free of dependencies on either, and keep those two independent of each other.
- The four crates are separate Cargo projects with no workspace. Pass `--manifest-path` from the repository root. `crates/reel-verify` holds the native developer tools and depends on none of the others.
- `main` is the only long-lived branch. Create each branch from `main`, merge it straight into `main`, then delete it. Do not create a `dev` branch.
- The Release Reel workflow builds and signs main pushes. The checks under Checks still run locally only.
- `README.md` owns build, run, and user data instructions. `docs/rust-player.md` owns the interface contract and playback ownership. `GLOSSARY.md` owns domain terms, and `docs/adr/` owns decisions.
- `docs/records/` and `docs/spec/` are ignored by Git and exist only on the owner's machine. Do not link to either from tracked files. `docs/records/` holds past migration, benchmark, and experiment logs; do not rewrite their results to match current code. `docs/spec/` describes planned work, not current behavior.
- Use the terms in `GLOSSARY.md` for new names, tests, interface text, and documentation. Existing identifiers and interface text may predate it, such as mpv's `playlist` for the Queue. Rename them only when the task asks. Update the glossary when a domain term is added or changes meaning.
- Read the relevant ADRs before changing the interface stack or playback ownership. Do not reverse a recorded decision without saying so.
- The release workflow adds its run number to the source patch version. Keep the workflow identity stable and never lower the source version. Keep `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and the `reel` package entry in `src-tauri/Cargo.lock` in sync.
- `src-tauri/mpv/` comes from `scripts/fetch-mpv.ps1`, which downloads the latest upstream release. `dist/` and `src-tauri/gen/` are generated. Do not hand-edit any of them.
- Update this file in the same change that makes one of its rules wrong or adds a convention future agents need.

## No comments

- Never write code comments in this repository, including inline, block, and documentation comments. This includes `TODO` and `shortcut:` markers. Report a known limit in your reply instead.
- `src-tauri/tests/no_comments.rs` enforces this on Git-listed and untracked files that are not ignored: Rust (including doc attributes), JavaScript, TypeScript, CSS, HTML, SVG, PowerShell, TOML, Python, and shell.

## Source language

- Write application code in Rust. `scripts/check-rust.ps1` fails on any `.ts` or `.tsx` file in the repository, when Rust is not the majority of the source bytes it counts, or when the release build stops starting with `trunk build` or invokes npm, Vite, or `tsc`.
- In application code, keep JavaScript that calls `window.__TAURI__` in the inline binding in `ui/src/bridge.rs`.
- Write developer tools that drive the native app in Rust, as binaries in `crates/reel-verify`. Neither the application build nor the native checks depend on Node.js.

## Playback worker

- Only the thread running `run_player` in `src-tauri/src/worker.rs` touches `Player` and its command pipe. Other threads send `Work` into its mailbox.
- Keep mpv's start off the main thread. Keep `--force-window=no` on its command line and set `wid` first, or mpv opens a window of its own.
- Keep file dialogs and long work off that thread. Dialogs run in `spawn_blocking` inside `player_action`, and marker analysis has its own thread.
- Keep the command and event pipes separate. Reads and writes on one pipe block each other.
- Pass every mpv process Reel spawns to `job::kill_with_reel`, so mpv cannot outlive a Reel that was killed or crashed.
- Increase `Player`'s revision for every change the interface must show. The interface drops snapshots whose revision is not newer.
- Only `player_snapshot` and the `player-state` event that follows a Queue change carry the Queue. Send every other `View` through `without_queue`, and read a received one through `restore_queue`.
- Send every `View` that leaves the worker through `Publisher`. It keeps the revision that progress updates must match. A view sent another way stops the timeline until the next state change.
- mpv events are collected for up to 16 ms into one `player-state`. Send nothing when `PlayerState::apply` reports no change.
- `time-pos` and `demuxer-cache-time` changes go out as `player-progress`, at most every 200 ms, which applies only on top of the matching full snapshot. Other changes need `player-state`.
- Coalesce only consecutive previews. `coalesce_seek_previews` and `replaces_preview` must never cross an exact seek or an unrelated action.

## Adding actions and mpv properties

- Add an action to `Action` in `crates/reel-model/src/lib.rs`, then handle it in `Player::dispatch`. `dispatch` ends in `_ => {}`, so a missing arm compiles and silently does nothing. Add a test that proves the arm runs.
- Before an action that toggles or steps a value, call `refresh` for that property. The copy in `PlayerState` can be older than a quick series of actions. `TogglePause` skips it away from the end of the media: one `cycle` lets mpv use its live value and pauses sooner. For that check, `Player::seek` and `SeekBy` put the new position in `PlayerState` at once.
- Send commands that do not depend on each other through `request_all`. Each `request` waits for its own answer from mpv.
- An action that needs a native dialog is resolved in `player_action` before it reaches the worker.
- Space and Enter activate a focused button, and a focused slider keeps its keys, only after Tab navigation. After a pointer press, every shortcut applies, so focus a mouse action leaves behind cannot swallow a shortcut.
- A held key repeats only for the actions in `repeats_while_held` in `ui/src/lib.rs`. Add a new adjustment there, and leave toggles out. `browser_command` lists the WebView2 keys that Reel blocks.
- A new keyboard shortcut goes in `shortcut` in `ui/src/lib.rs`, in the list in `help_view`, and in the `shortcuts_cover_playback_without_ctrl_leaking` test.
- To read a new mpv property, add it to `OBSERVED`, add a `PlayerState` field and its default, and add an arm to `PlayerState::apply`. `apply` also ignores unknown names.
- `PlayerState` serializes in kebab-case. In `apply`, turn a null or invalid mpv value into a safe default.

## Resume, queue, and saved data

- Call `persist_resume_before_switch` before a command that switches or replaces the current file, and abort the switch if it fails. Otherwise the person loses their Resume Position. `shutdown` applies the same `should_resume` rule itself.
- Start a queue entry with `playlist-play-index`. A write to `playlist-pos` does nothing when mpv already marks that entry as current, and mpv does so while it starts.
- Resolve queue actions by entry ID against mpv's live playlist, as `queue_entry` and `move_queue` do. Positions held by the interface can be stale.
- Add several files through `append_media`. One `loadfile` per file blocks the worker for a large folder.
- Report queue changes to `QueueStore`. Call `mark_edited` after a person's edit and `observe_change` for playback movement. Wrap a replacement in `begin_replacement` and `track_replacement`. These keep Unavailable Media in the Saved Queue until a replacement loads.
- Save through `write_json`, which replaces the file atomically. For `playlists.json`, `intro-ranges.json`, `markers.json`, and `intro-prints.json`, take `lock_for_update` and re-read inside the lock, because several Reel windows can write them. `edit_store` does both for `markers.json`.
- Keep saved JSON readable by the new version: give new fields a default and do not rename existing ones. A `preferences.json` or `queue.json` that fails to parse loads as empty, and a later save overwrites it.
- Set `REEL_CONFIG_DIR` and `WEBVIEW2_USER_DATA_FOLDER` to temporary directories when you launch Reel for testing. Without them it reads and writes the person's real data.

## Intro and credits detection

- Increment `VERSION` in `src-tauri/src/player/markers.rs` when a change alters analysis results. Otherwise cached results keep being used.
- Increment `PRINT_VERSION` in `src-tauri/src/player/markers/learned.rs` when a change alters the audio fingerprint. Old Learned Intros are then ignored. Those from Saved Intros are rebuilt while their files exist.
- Only the analyzer thread decodes audio, through `Prints::load` or `Prints::get`, and adds Learned Intros. Do not start analysis before `playback-restart`, because it competes with mpv for the processor while a video opens. Call `Analyzer::interrupt` when other Media opens, for the same reason. Shutdown calls `Analyzer::stop`, so no decoder outlives Reel; long analysis work must keep checking `cancelled`. Read `docs/adr/0003-learn-intros-per-series.md` before adding another intro source.
- Preserve `intro_dismissed` when re-analyzing an unchanged file, and cache only complete analyses.
- Opening a file and restoring a one-entry queue both use `later_episodes`. Check both when you change episode parsing.

## Interface

- `app.rs`, `bridge.rs`, and `widgets.rs` compile only for `wasm32`, so host tests never build them. Put testable logic in `ui/src/lib.rs`, `skip.rs`, or `title.rs`, and run the WebAssembly Clippy check after interface changes.
- In Cinema Mode, `App::update` drops every `Msg` missing from its allow-list. Add a new background or reply message to that list, and disable or hide each new control while `self.cinema` is set.
- A new Tauri window method needs its permission in `src-tauri/capabilities/default.json`.
- A new `Icon` name needs a path in `ui/src/widgets.rs`. An unknown name renders an empty icon without an error.
- The Queue panel renders only the rows near the scroll position when the Queue has more than 60 Queue Entries, so every row must stay `--queue-row` high.
- `player-progress` redraws only `SeekRow`. If another part of `App` starts to depend on the position, make `App::progress` return `true` when that part changes.
- Read layout sizes in the `ResizeObserver` message. Reading one in `rendered` forces a layout before the first paint.
- Do not re-render when nothing visible changed. Pointer movement over visible controls returns `false` through `PointerWake`.
- `crates/reel-verify/src/bin/verify-subtitles/` and `scripts/check-cinema.js` find elements by ID, class, label, and text. Update them with the markup they check. `check-cinema.js` is evaluated inside the page, so it stays JavaScript.

## Style

- Update a shared saved file from its contents on disk, not from the copy in memory.

Good:

```rust
let path = self.preferences_path.with_file_name("intro-ranges.json");
let _lock = lock_for_update(&path)?;
let mut ranges: BTreeMap<String, IntroRange> = read_json_or_default(&path)?;
ranges.insert(media, range);
write_json(&path, &ranges)?;
self.intro_ranges = ranges;
```

Bad:

```rust
self.intro_ranges.insert(media, range);
write_json(&path, &self.intro_ranges)?;
```

## Testing

- Test playback policy in `src-tauri/src/player_tests.rs` with `RecordingMpv`. Set `fail` to reject a command, use `set_position` for timing, and assert on sent commands, `view()`, or saved files.
- Run interface tests with `--lib`.
- `reel-model` has no tests. Running `cargo test` on it creates an untracked `Cargo.lock`.
- `real_episode_markers` is ignored by default. To run it, set `REEL_MPV` and `REEL_MARKER_SAMPLE`.
- Rust tests do not cover the packaged application. Use the native checks for changes to startup, IPC, the interface, or real mpv behavior.
- Run the native checks yourself after a change they cover, without asking first. Do not report them as unverified or hand them to the owner.
- Native UI checks open real windows. Use silent fixtures and keep `ao=null` in the isolated mpv configuration for `verify-subtitles`. The startup smoke test uses `--quiet` to keep its window hidden. Rebuild with the embedded-asset command before running either check. `cargo test` on `src-tauri`, which `check-comments.ps1` also runs, replaces `target/debug/reel.exe` with a dev build that loads `localhost`, so rebuild after it.

## Checks

Run from the repository root, one at a time and in this order. The `.tests.ps1` scripts write temporary violations into the tree, so a gate running alongside them can fail.

```powershell
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo fmt --manifest-path ui/Cargo.toml -- --check
cargo fmt --manifest-path crates/reel-model/Cargo.toml -- --check
cargo fmt --manifest-path crates/reel-verify/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml -- -D warnings
cargo clippy --manifest-path ui/Cargo.toml --target wasm32-unknown-unknown -- -D warnings
cargo clippy --manifest-path crates/reel-verify/Cargo.toml -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path ui/Cargo.toml --lib
./scripts/check-rust.ps1
./scripts/check-rust.tests.ps1
./scripts/check-comments.ps1
./scripts/check-comments.tests.ps1
```

- The existing `.rsrc merge failure: multiple non-default manifests` linker warning does not fail the build.

Native checks, after the build. `verify-subtitles` needs `ffmpeg` on `PATH`:

```powershell
cargo tauri build --debug --no-bundle --ci --config src-tauri/tauri.conf.json
./scripts/smoke-player.ps1
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe --player-features
```

When shipping, also build the installer. Building it does not authorize installing it:

```powershell
cargo tauri build --ci --config src-tauri/tauri.conf.json
```
