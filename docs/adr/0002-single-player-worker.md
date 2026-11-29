# One native worker owns playback state and preferences

A single Rust worker owns the mpv command connection, playback state, queue policy, and preferences; commands and mpv events reach it through one mailbox. One owner avoids shared-state lock ordering across playback and persistence. The interface sends semantic actions rather than raw mpv commands and receives revisioned state, which keeps protocol details out of components and lets it discard stale updates; it owns only temporary interaction state and editing drafts. See [Rust player ownership](../rust-player.md).
