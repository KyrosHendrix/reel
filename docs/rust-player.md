# Rust player ownership

Reel keeps its React components and styles. Rust owns playback state, mpv commands, file dispatch, seek scheduling, and preferences. Completion requires the existing controls and shortcuts to work against the native app, with frontend tests, Rust behavior tests, and native playback verification passing.

The baseline is 29 frontend tests and one Rust resume test. The migration changes the hook, IPC contract, browser preview, native engine, tests, and README. It does not change the visual component system.

## Caller contract

The interface calls `player_snapshot` once after subscribing to `player-state`, then calls `player_action` with a tagged action such as `{ type: "seek", fraction: 0.5, exact: true }`. Both responses and events carry a revision, player state, and preferences. The interface discards older revisions. Native notifications arrive on `player-notice`.

## Designs considered

Candidate A gives the command handler and event reader shared mutexes for state, preferences, and the mpv connection. This keeps startup simple but requires every operation to understand lock order and lets multiple threads mutate the model.

Candidate B gives one worker ownership of the connection, state, and preferences. Commands and mpv events enter its mailbox. This hides serialization and persistence behind two Tauri commands and keeps mpv details out of React.

Candidate B is the base. The event reader retains its separate mpv pipe because reads and writes on one pipe block each other. The bounded mailbox coalesces consecutive seek previews while preserving final seeks and other actions as ordering barriers. Browser preview is a development-only simulation of the semantic API.

The choices apply redesign-from-first-principles and minimize-reader-load: playback has one owner and callers name user actions. Migrate-callers-then-delete-legacy-apis requires removing the generic frontend mpv command API in the same change.

## State and persistence

`player.rs` defines the player state, actions, preferences, and behavior against an mpv transport. `main.rs` handles process lifetime, the mailbox, Tauri commands, and event forwarding. Preferences live in the application configuration directory. The first snapshot can import old webview preferences once; existing native preferences win thereafter. Startup files load in Rust once, independently of React mounts.

## Verification sequence

1. Capture the existing frontend baseline.
2. Exercise Rust playback behavior with a recording transport, including failure and boundary cases.
3. Migrate every component and browser preview to semantic actions. Exercise rendered controls with the new IPC contract.
4. Run the frontend build, Rust tests, and bundled native smoke test.
5. Run the native subtitle verification against an isolated configuration directory and inspect the recorded artifacts.

The initial migration did not include publishing or installation. The follow-up request authorized committing and pushing all changes and reinstalling the installed application.
