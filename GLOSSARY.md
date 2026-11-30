# Reel

A desktop media player: what a person watches or listens to, what plays next, and which parts of it they can skip.

## Language

### Playing

**Media**:
A local file or URL that Reel can play. A subtitle file is not Media; it accompanies Media.
_Avoid_: Video (when audio also applies), item, track

**Track**:
One selectable video, audio, or subtitle stream within a piece of **Media**.
_Avoid_: Using "track" for a piece of **Media** or a **Queue Entry**

**Resume Position**:
The place where a piece of **Media** starts the next time it is opened. Switching away or quitting keeps one if the Media is at least two minutes long and playback is at least ten seconds from both its start and end, and otherwise discards it.
_Avoid_: Bookmark, watch-later, progress

### Queue and playlists

**Queue**:
The ordered list of **Media** that Reel is playing through now.
_Avoid_: Playlist, up next

**Queue Entry**:
One position in the **Queue**. The same **Media** can occupy more than one Queue Entry.
_Avoid_: Item, playlist entry

**Saved Queue**:
The **Queue** Reel remembers between launches and restores when it is opened without **Media**. **Unavailable Media** is not dropped from it merely because a restore or a replacement Queue failed to load.
_Avoid_: History, session, playlist

**Playlist**:
A named copy of a **Queue** that a person saves to open or export later. Changing the Queue does not change the Playlist.
_Avoid_: Saved queue

**Unavailable Media**:
A local file listed in a **Saved Queue** or **Playlist** that cannot currently be found, such as one on a disconnected drive.
_Avoid_: Deleted, broken, offline entry

### Episodes

**Episode**:
**Media** whose file name identifies a series and an episode number, with or without a season number.
_Avoid_: Part, chapter

**Later Episode**:
An **Episode** of the same series, in the same folder, that comes after the current one by season and number. Opening or restoring a single local Episode adds its Later Episodes to the **Queue**.
_Avoid_: Next episode (for the whole set)

**Release**:
One particular file of an **Episode**, distinguished from other files of that Episode by quality or source. Only one Release of each Later Episode joins the **Queue**.
_Avoid_: Version, duplicate

**Comparison Episode**:
Another **Episode** of the same season whose audio is compared with the current one to find a **Detected Intro** or **Detected Credits**.
_Avoid_: Partner, reference file

### Skipping

**Chapter**:
A timestamped, optionally titled division that comes embedded in **Media**.
_Avoid_: Marker, segment

**Skip Segment**:
A stretch of **Media** a person may want to pass over: a recap, intro, credits, or preview.
_Avoid_: Marker, section

**Labelled Segment**:
A **Skip Segment** recognised from the title and placement of a **Chapter**.
_Avoid_: Chapter marker, chapter intro

**Saved Intro**:
The intro start and end a person sets for one piece of **Media**. It overrides both a labelled intro and a **Detected Intro**.
_Avoid_: Intro timing, custom intro, manual marker

**Detected Intro**:
An intro Reel infers from audio shared with a **Comparison Episode** or, where that finds none, with a **Learned Intro**. It applies only where there is no **Saved Intro** and no labelled intro.
_Avoid_: Auto intro

**Learned Intro**:
The audio fingerprint of one intro that Reel keeps for a series and season, taken from a **Saved Intro** or from a **Detected Intro** found with a **Comparison Episode**, so that it can find the same intro in another **Episode** that has no usable Comparison Episode.
_Avoid_: Template, intro database, signature

**Ignored Intro**:
A **Detected Intro** that a person has rejected for one piece of **Media**. It stays rejected while that file is unchanged. Rejecting it also discards a **Learned Intro** that came from a Detected Intro and produced it, or that was taken from that Media.
_Avoid_: Cleared intro, deleted intro

**Detected Credits**:
The point where Reel infers an **Episode**'s closing credits begin, from audio shared with a **Comparison Episode**.
_Avoid_: Outro, credits marker

**Skip Prompt**:
The offer, shown while playback is inside a **Skip Segment**, to jump past it or to move on to the next **Queue Entry**. Reel never skips without the person choosing to.
_Avoid_: Auto-skip, skip marker

### Viewing

**Cinema Mode**:
A state in which the playback controls are locked so that stray input cannot change playback, until the person unlocks it.
_Avoid_: Fullscreen, theatre mode

**Subtitle Appearance**:
A person's chosen font, size, colours, outline, and vertical position for subtitles, applied to all **Media**. Subtitles use a soft shadow when the outline is off.
_Avoid_: Subtitle style, theme
