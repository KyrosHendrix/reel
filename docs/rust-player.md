# Rust player ownership

Rust owns both Reel's interface and playback policy. The UI runs as Yew WebAssembly inside Tauri; the native player worker controls mpv. [ADR 0001](adr/0001-rust-interface-in-transparent-webview.md) records the choice to keep the transparent webview. Domain terms are defined in the [glossary](../GLOSSARY.md). The ownership decision is recorded in [ADR 0002](adr/0002-single-player-worker.md).

## Caller contract

The interface subscribes to `player-state` and `player-notice` before calling `player_snapshot`. It sends tagged `player_action` requests. Responses and state events contain a revision, player state, and preferences. `crates/reel-model` defines their serialization for both sides, so the interface cannot silently drift from a separately maintained TypeScript schema.

The UI accepts the first snapshot, including revision zero, then discards equal or older revisions. It parses events into Rust types and ignores malformed event payloads. Native notifications arrive on `player-notice`.

## Playback worker

One worker owns the mpv command connection, playback state, and persisted preferences. Commands and mpv events enter its bounded mailbox. The event reader has a separate mpv pipe because reads and writes on one pipe block each other.

The worker connects to mpv on its own thread, so the window appears before mpv answers. Actions sent earlier wait in the mailbox.

One file load makes mpv report many properties. The worker collects them for up to 16 ms and sends one snapshot. Progress updates carry only the position and buffered time, and apply on top of the snapshot with the same revision. The worker saves changed data when 300 ms pass without an action, or after 2 seconds at most.

The worker coalesces consecutive seek previews without crossing exact seek commits or other actions. The interface also collapses queued seek previews and subtitle drafts, keeping the final request and preserving intervening actions.

`src-tauri/src/player.rs` validates mpv properties, dispatches actions, and saves preferences. `src-tauri/src/worker.rs` handles the mpv pipes, the mailbox, and the updates to the interface. `src-tauri/src/main.rs` handles process lifetime, Tauri commands, and file dialogs. Command-line files open during native startup, independently of interface initialization.

## State and persistence

The native worker owns volume, remaining-time preference, subtitle appearance, the saved queue, playlists, and saved intros. A separate analyzer thread detects intros and credits, caches them in `markers.json`, keeps the learned intros in `intro-prints.json`, and sends the results to the worker's mailbox; the worker records ignored intros in `markers.json` and discards the rejected learned intro, both under a file lock. After a saved intro changes or a detected intro is ignored, the worker asks the analyzer to look at the current file again. A snapshot carries either a detected intro or the reason there is none. The interface owns only temporary drafts, the open menu, queue visibility, and window-interaction state.

Preferences keep the existing configuration path and JSON shape. The first snapshot can import old webview preferences once; existing native preferences win afterward. Tests isolate both native configuration and the webview profile.

## Verification

Rust tests exercise normalization, resume boundaries, dispatch order, failed commands, preferences, and preview ordering. The `verify-subtitles` binary in `crates/reel-verify` drives the packaged Yew interface and queries the actual mpv process. It also checks saved settings after restart and the rendered subtitle pixels.

The source-language gate rejects any TypeScript file in the repository, a non-Rust source majority, or a release asset build that does not use Trunk. It counts real source files, including the developer tools, without GitHub language overrides.
