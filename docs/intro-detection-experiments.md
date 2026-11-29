# Intro detection experiments, 28 November 2026

A record of the measurements behind [ADR 0003](adr/0003-learn-intros-per-series.md). Do not rewrite these results to match later code.

## Material

Three real Episodes of two series were available: one Dexter: Resurrection season 2 Episode and Monarch: Legacy of Monsters season 1 Episodes 4 and 5. None has Chapters, so no labelled intro Chapter could serve as a reference. Two films served as media with no series intro.

Reference times were read from video frames at quarter-second steps before any detector ran. They are the author's own labels, not independent ones, in seconds: sequence start, sequence end, first story frame.

| Episode | Start | End | Story resumes |
|---|---|---|---|
| Dexter S02E05 | 87.75 | 193.50 | 197.50 |
| Monarch S01E04 | 170.25 | 260.25 | 261.00 |
| Monarch S01E05 | 83.75 | 173.50 | 175.75 |

The Monarch pair and later windows of both films were set aside from tuning. The generated development set had 72 searches: four themes (three cut from film audio and one from the Dexter title sequence) placed at different times in film audio, with re-encoded copies, dialogue over the theme, a shortened theme, a changed theme, no theme, a short sting, and a sped-up theme. The two sides of each pair used different filler audio.

## Limits, fixed before comparing

- Wrong prompts: none. A result is wrong if no intro exists, if the skip target is more than 2 s after the story resumes, if it starts more than 6 s early, or if it overlaps less than half of either the result or the reference.
- Misses where Reel holds the same intro audio from another Episode: at most 10% on generated audio, none on the held-out pair.
- Boundaries: start within 6 s; skip target between 5 s before the sequence end and 2 s after the story resumes.
- Background run time: 60 s for an analysis with Comparison Episodes, 20 s for a Learned Intro search.
- Storage: 100 KB for each series and season, 10 MB for 100.

## Before the change

With the files as they were on disk, none of the three Episodes had another Episode in its folder, and none got an intro. Given each other as Comparison Episodes, the Monarch pair matched at 170.37–260.54 and 83.65–173.82.

## Held-out results

| Case | Result |
|---|---|
| E04 alone and E05 alone, nothing learned | no intro, with the reason (unchanged: miss) |
| E04 Saved Intro, then E05 alone | 83.65–173.54, within limits |
| E05 Saved Intro, then E04 alone (matcher run in the Python port) | 170.46–260.22, within limits |
| Comparison of audio-only copies in one folder | 170.37–260.54, within limits |
| Intro learned from that comparison, then E05 alone | 83.65–173.82, within limits, but E05 took part in finding the stored range |
| Learned prints searched across series | no match |
| Learned prints against 32 film windows each | no match in 96 searches |
| Comparison of 120 pairs of film windows | no detection |
| Chromaprint, Saved Intro from the other Episode | end 21.3 s and 21.2 s short, outside limits |

## Installed application

The installed 0.1.2 build ran with temporary configuration and webview directories. Dexter S02E05 alone showed no Skip Prompt and gave the reason. After the Monarch E04 intro was marked through the menu, lone E05 got a Detected Intro of 83.65–173.54 in 3.3 s, the position stayed put until the prompt was clicked, and the click moved to 173.72. Ignoring it removed the prompt, before and after a restart. For a Skip Prompt on Dexter S02E05 from a Learned Intro, the source was a generated file holding E05's own title sequence between film audio, because no other Dexter Episode was available. It showed that the application path works, not that another Episode's audio would match. E05 got 93.89–192.03, with no prompt at 60 s or 210 s. The end is within limits. The start is 6.14 s late, 0.14 s over the limit, after 4 s of near silence in the sequence.

## Generated audio

These runs used a Python port of the Rust matcher, which agreed with it within 0.15 s on the Monarch pair.

With a Learned Intro from exact times and the 60% threshold, no result was wrong, and 216 searches across series matched nothing. Of 40 searches that held the same theme (same file, re-encoded, or with dialogue over it), 3 were missed (7.5%). Every result that missed the boundary limit fell short inside the intro; the largest end overshoot was 0.02 s. The boundary limit was not met: in the 48 searches with an intro, 14 results were within it and 23 were not. Two of the film-derived themes contain 4 and 10 seconds of near silence, which the fingerprint cannot match. All sped-up and shortened themes were missed.

Thresholds below 50% gave wrong results from a detected source. Saved Intros marked 6 or 15 s too wide lower the share that can match, so they miss more often: at 60%, 20 and 21 of 48.

Comparison between two Episodes, which this change leaves as it was, failed the wrong-result limit here: 2 re-encoded and 4 shortened cases matched less than half of the theme. Each ended at or before the true end.

Chromaprint, tuned on the same set, was within the boundary limit more often (25 results against 14). On the Dexter theme it was within every limit in 10 of 10 searches with the same theme, against 8 of 10.

## One file alone

The rule tried was two black stretches 60 to 135 s apart with no spoken subtitle line between them. It gave 88.0–193.4 and 93.3–193.4 for Dexter, 170.3–256.3 for E04, and 83.7–169.8 for E05. In the whole film that has subtitles it gave nothing. The other film has none, so the rule could not run; black stretches alone gave 55 candidates there. No Episode without an intro was available, and the rule was designed after looking at all three Episodes.

## Online databases

Queried with public IMDb identifiers, season and episode numbers only.

| Service | Dexter S02E01–E05 with an intro | Monarch S01E01–E06 with an intro | Against the local labels |
|---|---|---|---|
| IntroDB | 5 of 5 | 6 of 6 | 3 of 3 within limits |
| TheIntroDB | 4 of 5 (not E05) | 6 of 6 | E04 wrong (ends 30 s into the story), E05 end 10 s short |
| SkipDB | 5 of 5 | 0 of 6 | Dexter E05 wrong (marks the recap) |

Where IntroDB showed a submission count for these Episodes, it was one or two. SkipDB accepts a duration to adjust for another cut. IntroDB's read endpoint accepts none. SkipDB and IntroDB publish their data under the ODbL; SkipDB adds a reciprocity term and publishes terms of use. No terms of use were found for IntroDB or TheIntroDB.

## Not measured

No real series without an intro, no real changed intro audio, no real new season, and no real second Release of an Episode was available. No second Dexter Episode was available, so learning for that series was not tested on real audio. Run time with three real Comparison Episodes was not measured. Detected Credits were checked on a generated pair, which gave the same 490.87 s before and after the change.
