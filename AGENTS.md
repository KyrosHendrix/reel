- Reel is a Windows-only media player: a Yew WebAssembly interface in a transparent Tauri 2 webview over an external mpv process driven through a named pipe.
- Four separate Cargo projects with no workspace (pass `--manifest-path` from the repository root): `crates/reel-model` (shared types, no dependency on `src-tauri` or `ui`), `src-tauri` (`reel`), `ui` (`reel-ui`), and `crates/reel-verify` (standalone native tools). Keep `src-tauri` and `ui` independent of each other.
- `main` is the only long-lived branch; merge short-lived branches straight into `main` and delete them (no `dev` branch).
- The Release Reel workflow runs only on manual `workflow_dispatch` from `main` (checks below run locally only). Keep the workflow identity stable, never lower the source version, and keep `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and the `reel` entry in `src-tauri/Cargo.lock` in sync.
- `README.md` owns build, run, and user data instructions; `docs/rust-player.md` owns the interface contract and playback ownership; `GLOSSARY.md` owns domain terms; `docs/adr/` owns architecture decisions. Read the relevant ADRs before changing the interface stack, playback ownership, or intro sources, and do not reverse a recorded decision silently.
- Use `GLOSSARY.md` terms in new names, tests, UI text, and docs, and update it when domain terms change. Do not rename legacy identifiers (such as mpv's `playlist` for the Queue) unless asked.
- `docs/records/` (past logs; do not rewrite) and `docs/spec/` (planned work, not current behavior) are ignored by Git and exist only locally. Do not link to either from tracked files.
- Do not hand-edit `src-tauri/mpv/` (fetched by `scripts/fetch-mpv.ps1`), `dist/`, or `src-tauri/gen/`.

## Code rules

- Never write code comments of any kind (inline, block, doc comments, or Rust `#[doc]` attributes). `scripts/check-comments.ps1` (`src-tauri/tests/no_comments.rs`) enforces this across tracked and unignored source and config files.
- Write application code and native developer tools (`crates/reel-verify`) in Rust, with no TypeScript or Node.js dependency. Keep `window.__TAURI__` JavaScript glue inside `ui/src/bridge.rs`. Enforced by `scripts/check-rust.ps1`.

## Playback and worker

- Start mpv off the main thread with `--force-window=no` and set `wid` before `force-window`, or mpv opens its own window. Pass every spawned mpv process to `job::kill_with_reel` so it exits if Reel crashes or is killed.
- Keep file dialogs (`spawn_blocking` in `player_action`) and long work off the playback worker.
- Bump `Player`'s revision for every visible change (the interface drops non-newer revisions), and route every `View` leaving the worker through `Publisher` so `state_revision` for `player-progress` and `without_queue` omission stay in sync.
- `Player::dispatch` ends in `_ => {}`, so an unhandled `Action` compiles and silently no-ops. Cover every new arm with a test.
- Call `refresh` before toggling or stepping an mpv property (cached `PlayerState` can lag rapid actions), and batch independent mpv commands with `request_all`.
- Wire new mpv properties in both `OBSERVED` (`src-tauri/src/player.rs`) and `PlayerState::apply` (`crates/reel-model/src/lib.rs`), normalizing null or invalid values. `apply` silently ignores unknown names.

## Resume, queue, saved data, and markers

- Call `persist_resume_before_switch` before any command that switches or replaces the current Media, and abort the switch on error.
- Start a Queue Entry with `playlist-play-index` (`playlist-pos` no-ops when mpv already marks that entry current while starting).
- Resolve queue actions by entry ID against mpv's live playlist rather than stale UI indices, and add multiple files through `append_media`.
- Report queue changes to `QueueStore` (`mark_edited` for user edits, `observe_change` for playback movement, `begin_replacement` and `track_replacement` around replacements) so Unavailable Media stays in the Saved Queue until a replacement loads.
- Save JSON atomically through `write_json`. For `playlists.json`, `intro-ranges.json`, `markers.json`, and `intro-prints.json`, acquire `lock_for_update` and re-read from disk inside the lock because multiple Reel windows can write them (`edit_store` handles both for `markers.json`).
- Keep saved JSON backward-compatible (default new fields, never rename existing ones). A `preferences.json` or `queue.json` that fails to parse loads as empty and is overwritten on the next save.
- Increment `VERSION` in `src-tauri/src/player/markers.rs` when changing analysis results, and `PRINT_VERSION` in `src-tauri/src/player/markers/learned.rs` when changing the audio fingerprint.
- Decode audio only on the analyzer thread after `playback-restart`, and keep checking `cancelled` in long analysis work so `Analyzer::interrupt` and `Analyzer::stop` end decoders promptly.

## Interface

- `app.rs`, `bridge.rs`, and `widgets.rs` compile only for `wasm32`, so host tests never build them. Put testable logic in `ui/src/lib.rs`, `skip.rs`, or `title.rs`, and run the WebAssembly Clippy check after UI changes.
- In Cinema Mode, `App::update` drops every `Msg` missing from its allow-list. Add new background or reply messages there, and disable or hide new controls while `self.cinema` is set.
- Wire new keyboard shortcuts in `shortcut` (`ui/src/lib.rs`), `help_view` (`ui/src/app.rs`), and `repeats_while_held` for adjustments (not toggles).
- New Tauri window methods need permissions in `src-tauri/capabilities/default.json`.
- `Icon` (`ui/src/widgets.rs`) renders unknown names as empty SVGs without error.
- Queue virtualization (more than 60 Queue Entries) assumes every row stays `--queue-row` high.
- `player-progress` redraws only `SeekRow`. Make `App::progress` return `true` if another part of `App` starts depending on playback position.
- Read layout sizes in `ResizeObserver` callbacks rather than `rendered` to avoid forcing layout before first paint.
- `crates/reel-verify/src/bin/verify-subtitles/` and `scripts/check-cinema.js` (kept in JavaScript because it runs inside the page) match elements by ID, class, label, and text. Update them when changing that markup.
- For every UI or UX PR (except reverts), include before-and-after screenshots captured from real isolated Reel runs (temporary `REEL_CONFIG_DIR` and `WEBVIEW2_USER_DATA_FOLDER`, `ao=null`) in a clean `| Before | After |` or `| | Before | After |` table with bare images in cells (no `<br>` text dumps inside image cells), plus a short recording when motion or timing matters; upload PR-only assets to GitHub or the `docs/pr-screenshots` branch and never commit them to the PR branch.

## Checks

- Set `REEL_CONFIG_DIR` and `WEBVIEW2_USER_DATA_FOLDER` to temporary directories whenever you launch Reel for testing so you do not touch the owner's data.
- Do not run `cargo test` or `cargo clippy` directly on `crates/reel-model`; it has no tests and creates an untracked `Cargo.lock`.
- `real_episode_markers` is ignored by default; set `REEL_MPV` and `REEL_MARKER_SAMPLE` to run it.
- Run the native checks yourself after changes to startup, IPC, the interface, or real mpv behavior, without asking first or handing them off.
- Native UI checks open real windows; keep fixtures silent and keep `ao=null` in `verify-subtitles`'s isolated mpv config.
- Rebuild with the embedded-asset command before running native checks. `cargo test` on `src-tauri` (also invoked by `check-comments.ps1`) replaces `src-tauri/target/debug/reel.exe` with a dev build that loads `localhost`, so rebuild after it.
- The existing `.rsrc merge failure: multiple non-default manifests` linker warning does not fail the build.

Run from the repository root, one at a time and in this order (`.tests.ps1` scripts write temporary violations into the tree, so parallel gates can fail):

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

Native checks, after building embedded assets (`verify-subtitles` requires `ffmpeg` on `PATH`):

```powershell
cargo tauri build --debug --no-bundle --ci --config src-tauri/tauri.conf.json
./scripts/smoke-player.ps1
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe
cargo run --manifest-path crates/reel-verify/Cargo.toml --bin verify-subtitles -- src-tauri/target/debug/reel.exe --player-features
```

When shipping, also build the installer (building it does not authorize installing it):

```powershell
cargo tauri build --ci --config src-tauri/tauri.conf.json
```
